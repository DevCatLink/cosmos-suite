//! Installing, start markers and rollback.
//!
//! Files in `Updates\<App>\`:
//! - `installed.json`  what's installed and where (written by the app at every start)
//! - `pending.json`    a just-installed version that hasn't proven it starts yet + start attempts
//! - `last_good.json`  the last version that reached its first frame
//! - `last_apply.json` what the last install changed (for rollback)
//! - `skip.json`       versions that were rolled back (never offered again)
//! - `applying.json`   only while files are being swapped: what to put back after a power cut

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::manifest;
use crate::paths::{self, Paths};
use crate::stage;
use crate::sys;

/// How long a new version gets to reach its first frame.
pub const START_GRACE: Duration = Duration::from_secs(60);
/// Failed starts in a row before going back to the previous version.
pub const MAX_FAILED_STARTS: u32 = 2;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Installed { pub app: String, pub version: String, pub exe: PathBuf, pub install_dir: PathBuf, pub updated: u64 }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Pending { pub version: String, pub from_version: String, pub attempts: u32, pub since: u64 }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LastGood { pub version: String, pub at: u64 }

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LastApply {
    pub app: String,
    pub version: String,
    pub from_version: String,
    pub install_dir: PathBuf,
    pub exe: PathBuf,
    /// Files replaced (each has a `<file>.old` next to it).
    pub files: Vec<String>,
    /// Files that didn't exist before (removed on rollback).
    pub created: Vec<String>,
    pub at: u64,
    #[serde(default)]
    pub rolled_back: bool,
}

fn installed_file(p: &Paths, app: &str) -> PathBuf { p.app(app).join("installed.json") }
fn pending_file(p: &Paths, app: &str) -> PathBuf { p.app(app).join("pending.json") }
fn journal_file(p: &Paths, app: &str) -> PathBuf { p.app(app).join("applying.json") }
fn last_apply_file(p: &Paths, app: &str) -> PathBuf { p.app(app).join("last_apply.json") }

pub fn installed(p: &Paths, app: &str) -> Option<Installed> { paths::read_json(&installed_file(p, app)) }
pub fn pending(p: &Paths, app: &str) -> Option<Pending> { paths::read_json(&pending_file(p, app)) }
pub fn last_apply(p: &Paths, app: &str) -> Option<LastApply> { paths::read_json(&last_apply_file(p, app)) }
pub fn last_good(p: &Paths, app: &str) -> Option<LastGood> { paths::read_json(&p.app(app).join("last_good.json")) }

/// Every app that has started at least once with the updater built in.
pub fn installed_apps(p: &Paths) -> Vec<Installed> {
    let Ok(rd) = std::fs::read_dir(p.updates()) else { return vec![] };
    let mut v: Vec<Installed> = rd.flatten().filter_map(|e| paths::read_json::<Installed>(&e.path().join("installed.json")))
        .filter(|i| manifest::valid_app(&i.app)).collect();
    v.sort_by(|a, b| a.app.cmp(&b.app));
    v
}

/// "Roll back to previous" is possible: the running version came from an update that kept the old files.
pub fn can_roll_back(p: &Paths, app: &str, current: &str) -> bool {
    previous_kept(p, app).is_some_and(|l| l.version == current)
}

// ---------------------------------------------------------------- app side: start markers

static CURRENT: OnceLock<(String, String)> = OnceLock::new();
/// This process is a copy started from a backup or test folder.
static COPY: AtomicBool = AtomicBool::new(false);

/// The app was started from another folder than its own (`Galaxy<App>`) while the installed one is
/// still there. Such a copy must not record itself as the installed app, or updates and Start menu
/// entries would go to the backup or test folder.
pub fn is_copy(p: &Paths, app: &str, exe: &Path) -> bool {
    !crate::suite::in_own_folder(app, exe) && installed(p, app).is_some_and(|i| i.exe != exe && i.exe.is_file())
}

#[derive(Debug, PartialEq)]
pub enum Start { Normal, RollBack }

/// Count this start against a freshly installed version. Testable core of `app_start`.
pub fn start_check(p: &Paths, app: &str, version: &str) -> Start {
    let Some(mut pend) = pending(p, app) else { return Start::Normal };
    if pend.version != version { let _ = std::fs::remove_file(pending_file(p, app)); return Start::Normal; }
    if pend.attempts >= MAX_FAILED_STARTS { return Start::RollBack; }
    pend.attempts += 1;
    let _ = paths::write_json(&pending_file(p, app), &pend);
    Start::Normal
}

/// First line of `main()`. Records what's installed, counts the start of a new version, and if that
/// version already failed to start twice, hands over to `GalaxyUpdate --rollback` and exits.
pub fn app_start(app: &str, version: &str) {
    let _ = CURRENT.set((app.into(), version.into()));
    let p = Paths::system();
    let Ok(exe) = std::env::current_exe() else { return };
    if is_copy(&p, app, &exe) { COPY.store(true, Ordering::Relaxed); return; }
    let inst = Installed { app: app.into(), version: version.into(), install_dir: exe.parent().map(Path::to_path_buf).unwrap_or_default(), exe: exe.clone(), updated: paths::now_secs() };
    if installed(&p, app).as_ref().map(|i| (&i.version, &i.exe)) != Some((&inst.version, &inst.exe)) {
        let _ = paths::write_json(&installed_file(&p, app), &inst);
    }
    // several files opened at once start the app several times before the first one shows its window:
    // that isn't a failed start
    if pending(&p, app).is_some() && !sys::pids_of(&exe).is_empty() { return; }
    if start_check(&p, app, version) == Start::RollBack {
        paths::log(&p, &format!("{app} {version} failed to start twice: rolling back"));
        if spawn_helper(&["--rollback".into(), app.into(), "--restart".into(), quote(&exe.display().to_string())]) {
            std::process::exit(0);
        }
    }
}

/// The new version works: forget the pending marker, remember it as good, tidy old downloads.
pub fn mark_ok(p: &Paths, app: &str, version: &str) {
    if pending(p, app).is_some_and(|x| x.version == version) { let _ = std::fs::remove_file(pending_file(p, app)); }
    if last_good(p, app).map(|g| g.version) != Some(version.into()) {
        let _ = paths::write_json(&p.app(app).join("last_good.json"), &LastGood { version: version.into(), at: paths::now_secs() });
        stage::clean_old(p, app, version);
        stage::write_ready(p);
    }
}

/// Call after the first frame was shown. Needs `app_start` first (it knows the version).
pub fn mark_started_ok(app: &str) {
    if COPY.load(Ordering::Relaxed) { return; }
    if let Some((a, v)) = CURRENT.get().filter(|(a, _)| a == app) { mark_ok(&Paths::system(), a, v); }
}

/// The running app's id and version, as given to `app_start`.
pub fn current() -> Option<(&'static str, &'static str)> { CURRENT.get().map(|(a, v)| (a.as_str(), v.as_str())) }

// ---------------------------------------------------------------- starting the helper

/// `<own exe dir>\..\GalaxyUpdate\GalaxyUpdate.exe` (or this exe when it *is* the helper).
pub fn helper_exe() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    if exe.file_stem().is_some_and(|s| s.eq_ignore_ascii_case("GalaxyUpdate")) { return exe; }
    exe.parent().and_then(Path::parent).map(|d| d.join("GalaxyUpdate").join("GalaxyUpdate.exe")).unwrap_or_default()
}

pub fn helper_installed() -> bool { helper_exe().is_file() }

fn spawn_helper(args: &[String]) -> bool {
    let mut c = Command::new(helper_exe());
    c.args(args);
    sys::detached(&mut c).spawn().is_ok()
}

/// Quote one command-line part for `--restart "<exe> args"`.
pub fn quote(s: &str) -> String { if s.contains(' ') || s.is_empty() { format!("\"{s}\"") } else { s.into() } }

/// Split `"C:\a b\x.exe" --flag "c d"` into parts (double quotes group, no escapes needed for paths).
pub fn split_command(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut q, mut any) = (vec![], String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => { q = !q; any = true; }
            c if c.is_whitespace() && !q => { if any || !cur.is_empty() { out.push(std::mem::take(&mut cur)); } any = false; }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() { out.push(cur); }
    out
}

/// On exit: install the staged update (if any) once this process has gone. With `restart`, the
/// helper starts the app again afterwards (`restart_args` are passed to it, e.g. the open project).
pub fn spawn_apply(app: &str, restart: bool, restart_args: &[String]) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut a = vec!["--apply".into(), app.into(), dir.display().to_string(), "--pid".into(), std::process::id().to_string()];
    if restart {
        let mut cmd = quote(&exe.display().to_string());
        for x in restart_args { cmd.push(' '); cmd.push_str(&quote(x)); }
        a.push("--restart".into());
        a.push(cmd);
    }
    spawn_helper(&a)
}

/// "Roll back to previous": the helper waits for this process to exit, restores the old files and restarts.
pub fn spawn_rollback(app: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    spawn_helper(&["--rollback".into(), app.into(), "--pid".into(), std::process::id().to_string(), "--restart".into(), quote(&exe.display().to_string())])
}

// ---------------------------------------------------------------- helper side: apply + rollback

/// One install/rollback per app at a time. The file holds the owner's process id, so a lock left by a
/// crash or a power cut doesn't block anything (without an id it expires after 10 minutes).
pub(crate) struct Lock(PathBuf);
impl Lock {
    pub(crate) fn take(p: &Paths, app: &str) -> Result<Lock> {
        use std::io::Write;
        let f = p.app(app).join("busy.lock");
        std::fs::create_dir_all(p.app(app))?;
        if let Ok(m) = std::fs::metadata(&f) {
            let age = m.modified().ok().and_then(|t| t.elapsed().ok()).unwrap_or_default();
            let owner = std::fs::read_to_string(&f).ok().and_then(|s| s.trim().parse::<u32>().ok());
            if age > Duration::from_secs(600) || owner.is_some_and(sys::gone) { let _ = std::fs::remove_file(&f); }
        }
        let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&f)
            .map_err(|_| Error::Failed(format!("{} is already being updated.", crate::suite::display_name(app))))?;
        let _ = write!(file, "{}", std::process::id());
        Ok(Lock(f))
    }

    /// Waits for another install of the same app (a closing app starts its own installer when it has
    /// a download waiting, and Cosmos Update may be at it too).
    fn take_wait(p: &Paths, app: &str) -> Result<Lock> {
        for _ in 0..START_GRACE.as_secs() + 10 {
            if let Ok(l) = Lock::take(p, app) { return Ok(l); }
            std::thread::sleep(Duration::from_secs(1));
        }
        Lock::take(p, app)
    }
}
impl Drop for Lock { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

pub(crate) fn native(rel: &str) -> String { rel.replace('/', std::path::MAIN_SEPARATOR_STR) }
pub(crate) fn old_of(p: &Path) -> PathBuf { p.with_file_name(format!("{}.old", p.file_name().unwrap_or_default().to_string_lossy())) }

/// rename, falling back to copy + delete across drives.
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if let Some(d) = to.parent() { std::fs::create_dir_all(d)?; }
    std::fs::rename(from, to).or_else(|_| { std::fs::copy(from, to)?; std::fs::remove_file(from) })
}

/// Put a guard program (`suite::guards`) in place. Its name always leads to a complete program: the
/// new one is copied next to it, checked, and then takes the name in one step. Only a running guard
/// can't be replaced like that; it is renamed first (its session is up, so nothing starts it then).
pub(crate) fn place_guard(from: &Path, to: &Path) -> std::io::Result<()> {
    let want = manifest::sha256_file(from)?;
    if to.is_file() && manifest::sha256_file(to).is_ok_and(|h| h == want) { return Ok(()); }
    let part = to.with_file_name(format!("{}.part", to.file_name().unwrap_or_default().to_string_lossy()));
    let r = (|| {
        std::fs::copy(from, &part)?;
        std::fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
        if manifest::sha256_file(&part)? != want { return Err(std::io::Error::other("the copy is damaged")); }
        if std::fs::rename(&part, to).is_ok() { return Ok(()); }
        let old = free_old(to);
        std::fs::rename(to, &old)?;
        std::fs::rename(&part, to).inspect_err(|_| { let _ = std::fs::rename(&old, to); })
    })();
    if r.is_err() { let _ = std::fs::remove_file(&part); }
    r
}

#[derive(Clone)]
pub struct Restart { pub exe: PathBuf, pub args: Vec<String> }

impl Restart {
    pub fn parse(s: &str) -> Option<Restart> {
        let mut parts = split_command(s).into_iter();
        Some(Restart { exe: parts.next().filter(|e| !e.is_empty())?.into(), args: parts.collect() })
    }
    fn launch(&self) -> Option<std::process::Child> {
        let mut c = Command::new(&self.exe);
        c.args(&self.args);
        if let Some(d) = self.exe.parent() { c.current_dir(d); }
        // whoever reads what this helper prints must not wait for the app to end as well
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        sys::keep_output_private();
        sys::detached(&mut c).spawn().ok()
    }
}

/// If something went wrong after the app had closed for "Restart to update", open it again.
fn reopen<T>(r: Result<T>, restart: Option<Restart>) -> Result<T> {
    if let (Err(_), Some(x)) = (&r, restart) && sys::pids_of(&x.exe).is_empty() { x.launch(); }
    r
}

/// Before files are swapped: write down what is about to happen, so `recover` can undo it if the PC
/// goes off in the middle. Any `<file>.old` found next to these files afterwards is ours.
pub(crate) fn begin_swap(p: &Paths, rec: &LastApply) -> std::io::Result<()> {
    for f in &rec.files {
        let old = old_of(&rec.install_dir.join(native(f)));
        if old.exists() { std::fs::remove_file(&old)?; }
    }
    paths::write_json_durable(&journal_file(p, &rec.app), rec)
}
pub(crate) fn end_swap(p: &Paths, app: &str) { let _ = std::fs::remove_file(journal_file(p, app)); }

/// The app's helper program, ended so its files can be swapped. Dropped: started again if it's still
/// there (after an update the new one, after a failed one the old one).
struct HelperStopped(PathBuf);
impl Drop for HelperStopped {
    fn drop(&mut self) {
        if self.0.is_file() { Restart { exe: self.0.clone(), args: vec!["--background".into()] }.launch(); }
    }
}

/// End the helper if it's running. Never by force, and not while its window is open: there may be
/// text in it.
fn stop_helper(app: &str, dir: &Path) -> Result<Option<HelperStopped>> {
    let names = crate::suite::helpers(app);
    let Some(exe) = names.first().map(|n| dir.join(n)).filter(|e| !sys::pids_of(e).is_empty()) else { return Ok(None) };
    let name = crate::suite::display_name(app);
    if sys::has_window(&exe) { return Err(Error::Failed(format!("Close the small {name} writing window first, then try again."))); }
    let _ = sys::no_window(Command::new(&exe).arg("--quit")).spawn();
    let stopped = HelperStopped(exe);
    if names.iter().all(|n| sys::wait_exit(&dir.join(n), None, Duration::from_secs(10))) { return Ok(Some(stopped)); }
    Err(Error::Failed(format!("The {name} writing helper is still busy. Try again in a moment.")))
}

/// Undo an install that was cut off half way (the lock must be held). True = there was one.
fn recover(p: &Paths, app: &str) -> bool {
    let Some(rec) = paths::read_json::<LastApply>(&journal_file(p, app)) else { return false };
    let _helper = match stop_helper(app, &rec.install_dir) {
        Ok(h) => h,
        Err(e) => { paths::log(p, &format!("{app}: an interrupted install is undone later: {e}")); return false; }
    };
    // everything was in place and recorded, only the journal was still there
    if last_apply(p, app).is_some_and(|l| l.at == rec.at && l.version == rec.version) { end_swap(p, app); return false; }
    match restore(&rec) {
        Ok(()) => { end_swap(p, app); paths::log(p, &format!("{app}: an interrupted install was undone")); true }
        Err(e) => { paths::log(p, &format!("{app}: couldn't undo an interrupted install: {e}")); false }
    }
}

/// `recover` for every app: when Cosmos Update or its background checker starts.
pub fn recover_all(p: &Paths) {
    for e in std::fs::read_dir(p.updates()).into_iter().flatten().flatten() {
        let app = e.file_name().to_string_lossy().into_owned();
        if manifest::valid_app(&app) && journal_file(p, &app).exists() && let Ok(_lock) = Lock::take(p, &app) { recover(p, &app); }
    }
}

/// `--apply … --from-nowbar`: the user clicked Install in the Now Bar. An open window or a background
/// program that can't be asked to quit gets a hint instead of being ended.
pub fn apply_clicked(p: &Paths, app: &str, install_dir: &Path, log: &mut dyn FnMut(&str)) -> Result<String> {
    if !manifest::valid_app(app) { return Err(Error::Unsafe(format!("bad app name {app}"))); }
    let name = crate::suite::display_name(app);
    let exe = install_dir.join(paths::exe_name(app));
    let from = installed(p, app).map(|i| i.version).unwrap_or_default();
    let Some(rel) = stage::ready_in(p, app, &from).filter(|_| exe.is_file()) else {
        return Err(Error::Failed(format!("There's no update waiting for {name}.")));
    };
    let running = !sys::pids_of(&exe).is_empty();
    if running {
        if sys::has_app_window(&exe) { return Err(Error::Failed(format!("Close {name} first, then click Install again."))); }
        if !crate::suite::quits_when_asked(app) { return Err(Error::Failed(format!("{name} is running in the background. Its update is installed when it closes."))); }
    }
    let restart = running.then(|| Restart { exe: exe.clone(), args: vec!["--background".into()] });
    if running {
        let _ = sys::no_window(Command::new(&exe).arg("--quit")).spawn();
        if !sys::wait_exit(&exe, None, Duration::from_secs(10)) {
            return reopen(Err(Error::Failed(format!("{name} is still busy. Try again in a moment."))), restart);
        }
    }
    let msg = apply(p, app, install_dir, None, restart, log)?;
    // it didn't start and was taken back
    if installed(p, app).is_none_or(|i| i.version != rel.version) { return Err(Error::Failed(msg)); }
    Ok(msg)
}

/// `--apply`: wait for the app to exit, swap the staged files in (old ones become `.old`), record
/// everything for rollback, and optionally restart and watch the new version start.
pub fn apply(p: &Paths, app: &str, install_dir: &Path, pid: Option<u32>, restart: Option<Restart>, log: &mut dyn FnMut(&str)) -> Result<String> {
    if !manifest::valid_app(app) { return Err(Error::Unsafe(format!("bad app name {app}"))); }
    let installed = reopen(swap(p, app, install_dir, pid, log), restart.clone())?;
    match (installed, restart) {
        (Some(version), Some(r)) => watch_start(p, app, &version, r, log),
        (Some(version), None) => Ok(format!("Installed {} {version}.", crate::suite::display_name(app))),
        (None, r) => { if let Some(r) = r { r.launch(); } Ok(format!("Nothing to install for {}.", crate::suite::display_name(app))) }
    }
}

/// The version that was installed; None = nothing was waiting.
fn swap(p: &Paths, app: &str, install_dir: &Path, pid: Option<u32>, log: &mut dyn FnMut(&str)) -> Result<Option<String>> {
    let _lock = Lock::take_wait(p, app)?;
    let exe = install_dir.join(paths::exe_name(app));
    log(&format!("waiting for {} to close", exe.display()));
    if !sys::wait_exit(&exe, pid, START_GRACE) {
        return Err(Error::Failed(format!("{} is still open, so the update will be installed next time it closes.", crate::suite::display_name(app))));
    }
    let _helper = stop_helper(app, install_dir)?;
    recover(p, app);
    let from_version = installed(p, app).map(|i| i.version)
        .or_else(|| last_good(p, app).map(|g| g.version)).unwrap_or_default();
    let Some(rel) = stage::ready_in(p, app, &from_version) else { return Ok(None) };
    let stage_dir = p.stage(app, &rel.version);
    check_staged(&stage_dir, &rel)?;
    // not part of what can be rolled back; the app also works with the guard it has, or without one
    for g in rel.files.iter().filter(|f| crate::suite::is_guard(app, &f.path)) {
        if let Err(e) = place_guard(&stage_dir.join(native(&g.path)), &install_dir.join(native(&g.path))) {
            paths::log(p, &format!("{app}: couldn't replace {}: {e}", g.path));
            log(&format!("couldn't replace {}: {e}; the rest is installed", g.path));
        }
    }
    drop_previous(p, app);
    let own: Vec<&manifest::FileEntry> = rel.files.iter().filter(|f| !crate::suite::is_guard(app, &f.path)).collect();
    let (files, created) = own.iter().map(|f| f.path.clone()).partition(|f| install_dir.join(native(f)).exists());
    let rec = LastApply { app: app.into(), version: rel.version.clone(), from_version: from_version.clone(), install_dir: install_dir.into(), exe: exe.clone(), files, created, at: paths::now_secs(), rolled_back: false };
    let failed = |f: &str, e: std::io::Error| Error::Failed(format!("Couldn't replace {f}: {e}. Nothing was changed."));
    begin_swap(p, &rec).map_err(|e| failed(&paths::exe_name(app), e))?;
    for f in own {
        let dest = install_dir.join(native(&f.path));
        let step = (|| {
            // renaming works even for a DLL something still has loaded
            if rec.files.contains(&f.path) { std::fs::rename(&dest, old_of(&dest))?; }
            move_file(&stage_dir.join(native(&f.path)), &dest)
        })();
        if let Err(e) = step {
            log(&format!("couldn't replace {}: {e}; restoring", f.path));
            match restore(&rec) {
                Ok(()) => end_swap(p, app),
                // the journal stays: it's tried again at the next start
                Err(e) => return Err(Error::Failed(format!("Couldn't replace {} and couldn't put the old files back: {e}. They are next to it as .old files.", f.path))),
            }
            return Err(failed(&f.path, e));
        }
    }
    write_last_apply(p, &rec)?;
    paths::write_json_durable(&pending_file(p, app), &Pending { version: rel.version.clone(), from_version, attempts: 0, since: paths::now_secs() })?;
    let mut inst = installed(p, app).unwrap_or(Installed { app: app.into(), version: String::new(), exe, install_dir: install_dir.into(), updated: 0 });
    inst.version = rel.version.clone();
    inst.updated = paths::now_secs();
    let _ = write_installed(p, &inst);
    end_swap(p, app);
    let _ = std::fs::remove_dir_all(&stage_dir);
    stage::write_ready(p);
    let msg = format!("Installed {} {}.", crate::suite::display_name(app), rel.version);
    log(&msg);
    paths::log(p, &msg);
    Ok(Some(rel.version))
}

/// Every downloaded file is still the signed one; otherwise the download goes and is fetched again.
fn check_staged(stage_dir: &Path, rel: &manifest::Release) -> Result<()> {
    for f in &rel.files {
        if !manifest::valid_rel_path(&f.path) { return Err(Error::Unsafe(f.path.clone())); }
        if !manifest::file_matches(&stage_dir.join(native(&f.path)), f) {
            let _ = std::fs::remove_dir_all(stage_dir);
            return Err(Error::HashMismatch(f.path.clone()));
        }
    }
    Ok(())
}

/// Cosmos Update replaces itself while it runs: Windows lets a running exe be renamed, not deleted, so
/// an `.old` file that is still running gets company (`.old2`, …) instead of stopping the update.
/// Either all files are swapped or none.
pub fn install_self(p: &Paths, rel: &manifest::Release, dir: &Path) -> Result<()> {
    let app = crate::suite::SELF;
    let _lock = Lock::take(p, app)?;
    let stage_dir = p.stage(app, &rel.version);
    check_staged(&stage_dir, rel)?;
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = vec![];
    for f in &rel.files {
        let dest = dir.join(native(&f.path));
        let step = (|| -> std::io::Result<()> {
            let mut old = None;
            if dest.exists() {
                let to = free_old(&dest);
                std::fs::rename(&dest, &to)?;
                old = Some(to);
            }
            done.push((dest.clone(), old));
            move_file(&stage_dir.join(native(&f.path)), &dest)
        })();
        if let Err(e) = step {
            for (dest, old) in done.iter().rev() {
                let _ = std::fs::remove_file(dest);
                if let Some(o) = old { let _ = std::fs::rename(o, dest); }
            }
            return Err(Error::Failed(format!("Couldn't replace {}: {e}. Nothing was changed.", f.path)));
        }
    }
    let _ = std::fs::remove_dir_all(&stage_dir);
    mark_ok(p, app, &rel.version);
    Ok(())
}

/// `<file>.old`, or the next free name when that one can't be removed. Clears the others.
fn free_old(dest: &Path) -> PathBuf {
    let names: Vec<PathBuf> = std::iter::once(old_of(dest)).chain((2..10).map(|i| { let mut o = old_of(dest).into_os_string(); o.push(i.to_string()); o.into() })).collect();
    for n in &names { let _ = std::fs::remove_file(n); }
    names.iter().find(|n| !n.exists()).unwrap_or(&names[0]).clone()
}

/// Start the new version and give it START_GRACE to reach its first frame, twice; then roll back.
fn watch_start(p: &Paths, app: &str, version: &str, r: Restart, log: &mut dyn FnMut(&str)) -> Result<String> {
    for launch in 1..=MAX_FAILED_STARTS {
        let Some(mut child) = r.launch() else { return Err(Error::Failed(format!("Couldn't start {}.", r.exe.display()))) };
        // counted in steps, not by the clock: standby in between isn't the app's fault
        for _ in 0..START_GRACE.as_secs() * 2 {
            if pending(p, app).is_none_or(|x| x.version != version) { return Ok(format!("{} {version} started fine.", crate::suite::display_name(app))); }
            if child.try_wait().ok().flatten().is_some() { break; }
            std::thread::sleep(Duration::from_millis(500));
        }
        if pending(p, app).is_none_or(|x| x.version != version) { return Ok(format!("{} {version} started fine.", crate::suite::display_name(app))); }
        if child.try_wait().ok().flatten().is_none() { let _ = child.kill(); let _ = child.wait(); }
        log(&format!("{} {version} didn't start properly (try {launch})", crate::suite::display_name(app)));
        if pending(p, app).is_some_and(|x| x.attempts >= MAX_FAILED_STARTS) { break; }
    }
    rollback(p, app, None, Some(r), log).map(|m| format!("{} {version} didn't start twice. {m}", crate::suite::display_name(app)))
}

/// Keep exactly one previous version: drop the `.old` files of the update before this one.
pub(crate) fn drop_previous(p: &Paths, app: &str) {
    if let Some(prev) = last_apply(p, app) {
        for f in prev.files.iter().chain(&prev.created) { let _ = std::fs::remove_file(old_of(&prev.install_dir.join(native(f)))); }
    }
}

pub(crate) fn write_last_apply(p: &Paths, rec: &LastApply) -> std::io::Result<()> { paths::write_json_durable(&last_apply_file(p, &rec.app), rec) }
pub(crate) fn write_installed(p: &Paths, inst: &Installed) -> std::io::Result<()> { paths::write_json_durable(&installed_file(p, &inst.app), inst) }
/// Record what's installed (keeps the existing install folder; the exe path is updated).
pub fn record_installed(p: &Paths, app: &str, version: &str, exe: &Path) {
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let i = Installed { app: app.into(), version: version.into(), exe: exe.into(), install_dir: dir, updated: paths::now_secs() };
    let _ = write_installed(p, &i);
}

pub(crate) fn clear_pending(p: &Paths, app: &str) { let _ = std::fs::remove_file(pending_file(p, app)); }

/// "Go back to previous version" is possible: the last install kept the old files and wasn't undone yet.
/// Unlike `can_roll_back` this doesn't need the version to match (a side-loaded build's version is
/// only known once it has started).
pub fn previous_kept(p: &Paths, app: &str) -> Option<LastApply> {
    last_apply(p, app).filter(|r| !r.rolled_back && !r.files.is_empty()
        && r.files.iter().all(|f| old_of(&r.install_dir.join(native(f))).exists()))
}

/// Put the `.old` files back and remove files the update added. A guard stays as it is (Cosmos Update
/// up to 1.3.8 recorded it like any other file).
fn restore(rec: &LastApply) -> std::io::Result<()> {
    let mut result = Ok(());
    for f in rec.files.iter().filter(|f| !crate::suite::is_guard(&rec.app, f)) {
        let cur = rec.install_dir.join(native(f));
        let old = old_of(&cur);
        if !old.exists() { continue; }
        // a virus scanner may hold a new file for a moment
        let mut r = std::fs::rename(&old, &cur);
        for _ in 0..10 {
            if r.is_ok() { break; }
            std::thread::sleep(Duration::from_millis(200));
            r = std::fs::rename(&old, &cur);
        }
        if r.is_err() {
            // Windows doesn't replace a program that just ran while something still holds it, but it lets
            // it be renamed
            let aside = cur.with_file_name(format!("{}.failed", cur.file_name().unwrap_or_default().to_string_lossy()));
            let _ = std::fs::remove_file(&aside);
            if std::fs::rename(&cur, &aside).is_ok() {
                r = std::fs::rename(&old, &cur).inspect_err(|_| { let _ = std::fs::rename(&aside, &cur); });
                let _ = std::fs::remove_file(&aside);
            }
        }
        if r.is_err() { result = r; }
    }
    for f in rec.created.iter().filter(|f| !crate::suite::is_guard(&rec.app, f)) { let _ = std::fs::remove_file(rec.install_dir.join(native(f))); }
    result
}

/// `--rollback`: back to the version before the last update, and never offer the bad one again.
pub fn rollback(p: &Paths, app: &str, pid: Option<u32>, restart: Option<Restart>, log: &mut dyn FnMut(&str)) -> Result<String> {
    if !manifest::valid_app(app) { return Err(Error::Unsafe(format!("bad app name {app}"))); }
    // the app is closing either way: wait for it, so it can be opened again whatever happens here
    if let Some(pid) = pid { sys::wait_pid(pid, START_GRACE); }
    let msg = reopen(put_back(p, app, log), restart.clone())?;
    if let Some(r) = restart { r.launch(); }
    Ok(msg)
}

fn put_back(p: &Paths, app: &str, log: &mut dyn FnMut(&str)) -> Result<String> {
    let name = crate::suite::display_name(app);
    let _lock = Lock::take_wait(p, app)?;
    let Some(mut rec) = last_apply(p, app).filter(|r| !r.rolled_back) else {
        return Err(Error::Failed(format!("There's no previous version of {name} to go back to.")));
    };
    if rec.files.iter().any(|f| !old_of(&rec.install_dir.join(native(f))).exists()) {
        return Err(Error::Failed(format!("The previous version of {name} isn't there any more.")));
    }
    if !sys::wait_exit(&rec.exe, None, START_GRACE) {
        return Err(Error::Failed(format!("Close {name} first, then try again.")));
    }
    let _helper = stop_helper(app, &rec.install_dir)?;
    restore(&rec).map_err(|e| Error::Failed(format!("Couldn't put the previous version of {name} back: {e}.")))?;
    rec.rolled_back = true;
    write_last_apply(p, &rec)?;
    if !rec.version.is_empty() { stage::add_skipped(p, app, &rec.version); }
    let _ = std::fs::remove_file(pending_file(p, app));
    if let Some(mut inst) = installed(p, app) {
        inst.version = rec.from_version.clone();
        let _ = paths::write_json(&installed_file(p, app), &inst);
    }
    stage::write_ready(p);
    let msg = format!("Went back to {name} {}.", if rec.from_version.is_empty() { "(previous version)" } else { &rec.from_version });
    log(&msg);
    paths::log(p, &msg);
    Ok(msg)
}
