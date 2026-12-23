//! The window's state: the rows, what the workers report, dialogs, and the actions the UI calls.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use galaxy_update::paths::Paths;
use galaxy_update::suite::Status;
use galaxy_update::winget::Package;
use galaxy_update::{Config, State, Transport, access, status, sys};

use crate::gui::ops;
use crate::rows::{self, Inputs, Row};
use crate::gui::work::{self, Job, JobState, Sh, Shared, WJob};

/// The view to reopen next time (window_state's view.json).
#[derive(serde::Serialize, serde::Deserialize, Default, PartialEq, Clone)]
#[serde(default)]
pub struct View { pub other_open: bool, pub not_installed_open: bool }

pub enum Act { Rollback(String), UpgradeAll(Vec<Package>) }

pub struct Confirm { pub title: String, pub body: Vec<String>, pub button: String, pub danger: bool, pub act: Act }


/// Settings → Private downloads: the dialog that shows or takes the access code.
pub enum AccessDialog { Show(String), Enter { typed: String, error: Option<String> } }

pub struct App {
    pub p: Paths,
    pub root: PathBuf,
    pub sh: Sh,
    tx: Sender<Job>,
    wtx: Sender<WJob>,
    pub rows: Vec<Row>,
    rows_at: Instant,
    pub rows_ms: f32,
    pub icons: Vec<egui::TextureHandle>,
    pub view: View,
    pub notes_open: HashSet<String>,
    pub output_open: HashSet<String>,
    pub confirm: Option<Confirm>,
    pub background: bool,
    pub start_menu: bool,
    pub toast: Option<(bool, String, Instant)>,
    /// Phone data / metered: winget isn't run until the user asks.
    pub metered: bool,
    pub other_waiting: bool,
    pub focused: bool,
    pub restart_self: bool,
    pub quit: bool,
    pub show_connection: bool,
    pub access: Option<AccessDialog>,
    pub access_stored: bool,
    /// Updates come from GitHub: no access code, no publishing to a server.
    pub github: bool,
    /// This PC publishes, so it's the one that makes the access code.
    pub publishes: bool,
    check_started: Option<Instant>,
    pub check_ms: Option<f32>,
}

const ICON_PX: usize = 48;
const ICONS: &[u8] = include_bytes!("../../../../assets/app_icons.rgba");

impl App {
    pub fn new(ctx: &egui::Context, view: View) -> App {
        let p = Paths::system();
        let root = rows::root();
        let sh: Sh = Arc::new(Mutex::new(Shared::default()));
        {
            let ctx = ctx.clone();
            let mut s = sh.lock().unwrap();
            s.waker = Some(Arc::new(move || ctx.request_repaint()));
            // what the last check found, shown at once (display only; installing re-checks)
            s.manifest = rows::cached_manifest(&p);
        }
        let icons = ICONS.chunks_exact(ICON_PX * ICON_PX * 4).enumerate().map(|(i, px)| {
            ctx.load_texture(format!("app-icon-{i}"), egui::ColorImage::from_rgba_unmultiplied([ICON_PX, ICON_PX], px), egui::TextureOptions::LINEAR)
        }).collect();
        let tx = work::spawn_galaxy(sh.clone(), p.clone(), root.clone());
        let wtx = work::spawn_winget(sh.clone(), p.clone());
        let data = status::dir(&p);
        // a backup or test copy leaves links, sign-in entry and background checker to the real one
        let own = galaxy_update::suite::in_own_folder(galaxy_update::suite::SELF, &ops::exe_path());
        if own { ops::register_runtime(&data); }
        // background checker: on by default (once), and keep its sign-in entry pointing at this exe
        let mut settings = work::Settings::load(&p);
        if !own {
        } else if !settings.background_default_applied {
            ops::set_background(true);
            settings.background_default_applied = true;
            settings.save(&p);
        } else if ops::background_on() {
            // an older checker would keep doing things the old way until the next sign-in; the new one waits for it to leave
            if crate::gui::tray::outdated(&p) { ops::stop_tray(); ops::spawn(&ops::exe_path(), &["--tray"]); }
            ops::set_background(true);
        }
        let metered = sys::metered();
        let access_stored = access::load(&p).is_some();
        let github = !Config::load_from(&p).github.trim().is_empty();
        let publishes = Transport::from_config(&Config::load_from(&p)).is_ok();
        let mut app = App {
            p, root, sh, tx, wtx, rows: vec![], rows_at: Instant::now(), rows_ms: 0.0, icons, view,
            notes_open: HashSet::new(), output_open: HashSet::new(), confirm: None, background: ops::background_on(), start_menu: settings.start_menu, toast: None,
            metered, other_waiting: false, focused: true, restart_self: false, quit: false, show_connection: false, access: None, access_stored, github, publishes, check_started: None, check_ms: None,
        };
        app.refresh_rows();
        app.check_now();
        app
    }

    pub fn refresh_rows(&mut self) {
        let t = Instant::now();
        let running = ops::running_exes();
        let s = self.sh.lock().unwrap();
        self.rows = rows::compute(&self.p, &self.root, &Inputs {
            manifest: s.manifest.as_ref(), checked: s.checked, signature_failed: s.signature_failed, verified: &s.verified, running: Some(&running),
        });
        drop(s);
        self.rows_at = Instant::now();
        self.rows_ms = t.elapsed().as_secs_f32() * 1000.0;
    }

    /// Every frame: pick up what the workers did.
    pub fn poll(&mut self) {
        let (dirty, notices, checking) = {
            let mut s = self.sh.lock().unwrap();
            (std::mem::take(&mut s.dirty), std::mem::take(&mut s.notices), s.checking)
        };
        if let (Some(t), false) = (self.check_started, checking) { self.check_ms = Some(t.elapsed().as_secs_f32() * 1000.0); self.check_started = None; }
        // running apps change outside our control: look again now and then while in front
        if dirty || (self.focused && self.rows_at.elapsed() > Duration::from_secs(5)) { self.refresh_rows(); }
        if let Some((ok, m)) = notices.into_iter().last() { self.toast = Some((ok, m, Instant::now())); }
    }

    pub fn job(&self, app: &str) -> Option<JobState> { self.sh.lock().unwrap().jobs.get(app).cloned() }

    fn queue(&self, app: &str, j: Job) {
        self.sh.lock().unwrap().jobs.insert(app.into(), JobState::Queued);
        let _ = self.tx.send(j);
    }

    // ------------------------------------------------------------ Cosmos Studio actions

    /// F5 / "Check now": the server, and winget unless on phone data.
    pub fn check_now(&mut self) {
        if self.sh.lock().unwrap().checking { return; }
        self.check_started = Some(Instant::now());
        self.sh.lock().unwrap().checking = true;
        let _ = self.tx.send(Job::Check);
        if self.metered { self.other_waiting = true; } else { self.list_other(); }
    }

    pub fn list_other(&mut self) {
        self.other_waiting = false;
        if self.sh.lock().unwrap().w.checking { return; }
        self.sh.lock().unwrap().w.checking = true;
        let _ = self.wtx.send(WJob::List);
    }

    /// Sign the updates waiting on GitHub and put the signed line on the clipboard.
    pub fn sign_waiting(&mut self, ctx: &egui::Context) {
        let w = self.sh.lock().unwrap().waiting.clone();
        self.toast = Some(match galaxy_update::signing::sign(&self.p, &w) {
            Ok(line) => { ctx.copy_text(line); (true, "Signed and copied. Paste it where you got the check number (Ctrl+V).".into(), Instant::now()) }
            Err(e) => (false, e.to_string(), Instant::now()),
        });
    }

    pub fn update(&self, app: &str) { self.queue(app, Job::Update(app.into())); }
    pub fn install(&self, app: &str) { self.queue(app, Job::Install(app.into())); }

    /// The apps "Update all" touches: everything with an update except running apps whose update
    /// is already downloaded (those need "Restart to update", which closes them).
    pub fn update_all_targets(&self) -> Vec<&Row> {
        self.rows.iter().filter(|r| r.status.actionable() && !(r.running && !matches!(r.status, Status::UpdateAvailable { .. }))
            && self.job(r.app).is_none_or(|j| matches!(j, JobState::Failed(_)))).collect()
    }

    pub fn update_all(&self) {
        let targets: Vec<&'static str> = self.update_all_targets().iter().map(|r| r.app).collect();
        if targets.is_empty() { return; }
        let mut s = self.sh.lock().unwrap();
        for a in &targets { s.jobs.insert(a.to_string(), JobState::Queued); }
        drop(s);
        let _ = self.tx.send(Job::UpdateAll);
    }

    pub fn ask_rollback(&mut self, row: &Row) {
        let Some(prev) = &row.previous else { return };
        let to = if prev.from_version.is_empty() { "the version before the last update".to_string() } else { format!("version {}", prev.from_version) };
        let mut body = vec![format!("{} goes back to {to}.", row.name)];
        if row.running { body.push(format!("{} closes and opens again.", row.name)); }
        if !prev.version.is_empty() { body.push(format!("Version {} won't be offered again.", prev.version)); }
        self.confirm = Some(Confirm { title: "Go back to the previous version?".into(), body, button: "Go back".into(), danger: false, act: Act::Rollback(row.app.into()) });
    }

    // ------------------------------------------------------------ other apps

    pub fn upgrade(&self, p: &Package) {
        let mut s = self.sh.lock().unwrap();
        s.w.runs.insert(p.id.clone(), work::WingetRun { running: true, output: String::new(), code: None });
        drop(s);
        let _ = self.wtx.send(WJob::Upgrade(vec![p.clone()]));
    }

    pub fn other_all_targets(&self) -> Vec<Package> {
        let s = self.sh.lock().unwrap();
        s.w.list.iter().filter(|p| p.in_update_all() && !s.w.runs.get(&p.id).is_some_and(|r| r.running)).cloned().collect()
    }

    /// "Update all" for other apps: shows the list first (pressing the button is the consent for exactly these).
    pub fn ask_upgrade_all(&mut self) {
        let list = self.other_all_targets();
        if list.is_empty() { return; }
        let mut body: Vec<String> = list.iter().map(|p| format!("• {} ({} → {})", p.name, p.version, p.available)).collect();
        body.push("winget installs them one after the other. Some may show a Windows administrator prompt.".into());
        self.confirm = Some(Confirm { title: format!("Update {} other app{}?", list.len(), if list.len() == 1 { "" } else { "s" }), body, button: "Update".into(), danger: false, act: Act::UpgradeAll(list) });
    }

    pub fn accept(&mut self, a: Act) {
        match a {
            Act::Rollback(app) => self.queue(&app, Job::Rollback(app.clone())),
            Act::UpgradeAll(list) => {
                let mut s = self.sh.lock().unwrap();
                for p in &list { s.w.runs.insert(p.id.clone(), work::WingetRun { running: true, output: "Waiting…".into(), code: None }); }
                drop(s);
                let _ = self.wtx.send(WJob::Upgrade(list));
            }
        }
    }

    pub fn answer(&self, yes: bool) {
        if let Some(a) = self.sh.lock().unwrap().ask.take() { let _ = a.reply.send(yes); }
    }

    pub fn set_start_menu(&mut self, on: bool) {
        self.start_menu = on;
        let _ = self.tx.send(Job::StartMenu(on));
    }

    // ------------------------------------------------------------ private downloads

    pub fn show_access(&mut self) { if let Some(c) = access::load(&self.p) { self.access = Some(AccessDialog::Show(c.grouped())); } }
    pub fn enter_access(&mut self) { self.access = Some(AccessDialog::Enter { typed: String::new(), error: None }); }

    pub fn create_access(&mut self) {
        if access::load(&self.p).is_some() { return; }
        match access::Code::generate().and_then(|c| c.save(&self.p)) {
            Ok(()) => { self.access_stored = true; self.show_access(); }
            Err(e) => self.toast = Some((false, e.to_string(), Instant::now())),
        }
    }

    pub fn save_access(&mut self) {
        let Some(AccessDialog::Enter { typed, error }) = &mut self.access else { return };
        match access::Code::parse(typed).and_then(|c| c.save(&self.p)) {
            Err(e) => *error = Some(e.to_string()),
            Ok(()) => {
                self.access = None;
                self.access_stored = true;
                self.toast = Some((true, "The access code is stored.".into(), Instant::now()));
                self.check_now();
            }
        }
    }

    pub fn set_background(&mut self, on: bool) {
        ops::set_background(on);
        self.background = ops::background_on();
    }

    /// The ways tried in the last check (window or background checker).
    pub fn attempts(&self) -> Vec<work::Attempt> { galaxy_update::paths::read_json(&work::attempts_file(&self.p)).unwrap_or_default() }

    /// One line for the perf log: "home network ok 120 ms | …".
    pub fn ways_summary(&self) -> String {
        self.attempts().iter().map(|a| format!("{}: {} ({} ms)", a.way, a.outcome, a.ms)).collect::<Vec<_>>().join(" | ")
    }

    /// "Last checked: 5 min ago".
    pub fn last_checked(&self) -> String {
        let st = State::load_from(&self.p);
        if st.last_check == 0 { "Not checked yet".into() } else { format!("Last checked: {}", galaxy_update::controller::ago(st.last_check)) }
    }
}
