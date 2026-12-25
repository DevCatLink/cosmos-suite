//! Cosmos Update from the taskbar: once a day (the library's rules: AC power, unmetered, no game
//! running, 24 h since the last check) run `GalaxyUpdate.exe --check-all` in the background, then
//! read `Updates\ready.json` for the Control Center footer and a low-priority Now Bar item.
//! Installing stays in GalaxyUpdate.exe, a separate process by design: a click on Install runs it for one
//! app after the other, and for the taskbar itself last (it restarts).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_UPDATES: u32 = WM_APP + 32;
/// A click on Install is finished: say how it went.
pub const WM_UPDATES_DONE: u32 = WM_APP + 45;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
pub const APP_ID: &str = "Taskbar";

#[derive(Clone, Debug, Default, serde::Deserialize)]
pub struct ReadyApp { pub app: String, #[serde(default)] pub name: String, #[serde(default)] pub version: String }

impl ReadyApp {
    fn shown(&self) -> &str { if self.name.is_empty() { &self.app } else { &self.name } }
    fn label(&self) -> String { format!("{} {}", self.shown(), self.version) }
}

#[derive(Default, serde::Deserialize)]
struct Ready { #[serde(default)] apps: Vec<ReadyApp> }

/// The downloaded updates a click can install.
pub fn ready() -> Vec<ReadyApp> {
    if crate::config::sibling_exe("GalaxyUpdate").is_none() { return Vec::new(); }
    let p = crate::config::suite_dir().join("Updates").join("ready.json");
    let all = std::fs::read(p).ok().and_then(|b| serde_json::from_slice::<Ready>(&b).ok()).map(|r| r.apps).unwrap_or_default();
    offered(all, |app| folder(app).is_some())
}

/// What the banner says once an install is over: the first problem, or what's installed.
pub fn result() -> Option<Done> {
    let r = run();
    r.done.iter().find(|d| !d.ok).or(r.done.last()).cloned()
}

/// Run the daily check if the rules allow (cheap to call; e.g. at start and every few hours).
pub fn maybe_check(bar: HWND) {
    let Some(exe) = crate::config::sibling_exe("GalaxyUpdate") else { return };
    let b = bar.0 as isize;
    std::thread::Builder::new().name("update-check".into()).spawn(move || {
        crate::power::eco_thread();
        if !galaxy_update::should_check_now(false) { return; }
        use std::os::windows::process::CommandExt;
        if let Ok(mut c) = std::process::Command::new(exe).arg("--check-all").creation_flags(CREATE_NO_WINDOW).spawn() {
            let _ = c.wait();
        }
        unsafe { let _ = PostMessageW(Some(HWND(b as _)), WM_UPDATES, WPARAM(0), LPARAM(0)); }
    }).ok();
}

/// What can be installed with a click: apps that are there. Cosmos Update replaces itself when it checks.
fn offered(all: Vec<ReadyApp>, there: impl Fn(&str) -> bool) -> Vec<ReadyApp> {
    all.into_iter().filter(|a| a.app != galaxy_update::suite::SELF && there(&a.app)).collect()
}

/// The other apps, and whether the taskbar has an update too.
fn split(apps: &[ReadyApp]) -> (Vec<ReadyApp>, bool) {
    (apps.iter().filter(|a| a.app != APP_ID).cloned().collect(), apps.iter().any(|a| a.app == APP_ID))
}

/// The taskbar's own update, once the others are done. True: it is on its way, quit now.
pub fn install_own(apps: &[ReadyApp]) -> bool { split(apps).1 && galaxy_update::spawn_apply(APP_ID, true, &[]) }

fn folder(app: &str) -> Option<PathBuf> {
    galaxy_update::lifecycle::installed(&galaxy_update::Paths::system(), app).filter(|i| i.exe.is_file()).map(|i| i.install_dir)
}

/// How one install went, in words for the user.
#[derive(Clone, Debug, PartialEq)]
pub struct Done { pub ok: bool, pub title: String, pub text: String }

/// The last click on Install.
#[derive(Clone, Default)]
struct Run { busy: Option<String>, done: Vec<Done>, count: u32 }

static RUN: Mutex<Run> = Mutex::new(Run { busy: None, done: Vec::new(), count: 0 });
fn run() -> MutexGuard<'static, Run> { RUN.lock().unwrap_or_else(|e| e.into_inner()) }

/// What the Now Bar shows about updates. `install`: the button's label.
pub struct Item { pub id: String, pub title: String, pub text: String, pub install: Option<&'static str>, pub low: bool }

pub fn now_item(ready: &[ReadyApp]) -> Option<Item> { item(ready, &run()) }

fn item(ready: &[ReadyApp], run: &Run) -> Option<Item> {
    let names = ready.iter().map(ReadyApp::label).collect::<Vec<_>>().join(", ");
    let again = (!ready.is_empty()).then_some("Try again");
    if let Some(b) = &run.busy { return Some(Item { id: "updates:busy".into(), title: format!("Installing {b}\u{2026}"), text: String::new(), install: None, low: false }); }
    // what went wrong matters more than what worked
    if let Some(d) = run.done.iter().find(|d| !d.ok).or(run.done.last()) {
        return Some(Item { id: format!("updates:done:{}", run.count), title: d.title.clone(), text: d.text.clone(), install: again.filter(|_| !d.ok), low: false });
    }
    if ready.is_empty() { return None; }
    let id = ready.iter().map(|a| format!("{} {}", a.app, a.version)).collect::<Vec<_>>().join(",");
    Some(Item { id: format!("updates:ready:{id}"), title: format!("Updates ready ({})", ready.len()), text: names, install: Some("Install"), low: true })
}

fn arguments(app: &str, dir: &Path) -> Vec<String> { vec!["--apply".into(), app.into(), dir.display().to_string(), "--from-nowbar".into()] }

fn outcome(app: &ReadyApp, ok: bool, errors: &str) -> Done {
    if ok { return Done { ok, title: format!("{} is installed", app.label()), text: String::new() }; }
    let why = errors.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("The updater gave no reason.");
    Done { ok, title: format!("{} wasn't updated", app.shown()), text: why.into() }
}

fn run_helper(app: &ReadyApp, helper: &Path, args: &[String]) -> Done {
    use std::os::windows::process::CommandExt;
    match std::process::Command::new(helper).args(args).stdin(std::process::Stdio::null()).creation_flags(CREATE_NO_WINDOW).output() {
        Ok(o) => outcome(app, o.status.success(), &String::from_utf8_lossy(&o.stderr)),
        Err(e) => outcome(app, false, &format!("Couldn't start Cosmos Update: {e}")),
    }
}

/// The click on Install: GalaxyUpdate.exe swaps the files of one app after the other in the background.
/// `WM_UPDATES` when something changed, `WM_UPDATES_DONE` at the end (then it's the taskbar's turn).
pub fn install(apps: &[ReadyApp], bar: HWND) {
    if apps.is_empty() { return; }
    let (apps, _) = split(apps);
    if apps.is_empty() { unsafe { let _ = PostMessageW(Some(bar), WM_UPDATES_DONE, WPARAM(0), LPARAM(0)); } return; }
    {
        let mut r = run();
        if r.busy.is_some() { return; }
        *r = Run { busy: Some(apps[0].label()), done: Vec::new(), count: r.count + 1 };
    }
    let b = bar.0 as isize;
    let post = move |m| unsafe { let _ = PostMessageW(Some(HWND(b as _)), m, WPARAM(0), LPARAM(0)); };
    let started = std::thread::Builder::new().name("update-install".into()).spawn(move || {
        for a in &apps {
            run().busy = Some(a.label());
            post(WM_UPDATES);
            let done = match (crate::config::sibling_exe("GalaxyUpdate"), folder(&a.app)) {
                (Some(helper), Some(dir)) => run_helper(a, &helper, &arguments(&a.app, &dir)),
                (None, _) => outcome(a, false, "Cosmos Update isn't installed."),
                (_, None) => outcome(a, false, "The app isn't there any more."),
            };
            crate::modules::log(&format!("updates: {}{}{}", done.title, if done.text.is_empty() { "" } else { ": " }, done.text));
            run().done.push(done);
        }
        let mine = { let mut r = run(); r.busy = None; r.count };
        post(WM_UPDATES_DONE);
        // good news goes by itself, a problem stays until it's dismissed or tried again
        std::thread::sleep(std::time::Duration::from_secs(30));
        let mut r = run();
        if r.count == mine && r.busy.is_none() && r.done.iter().all(|d| d.ok) { r.done.clear(); drop(r); post(WM_UPDATES); }
    });
    if started.is_err() { run().busy = None; }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, v: &str) -> ReadyApp { ReadyApp { app: id.into(), name: format!("Cosmos {id}"), version: v.into() } }
    fn done(ok: bool, title: &str, text: &str) -> Done { Done { ok, title: title.into(), text: text.into() } }

    #[test]
    fn only_what_a_click_can_install_is_offered() {
        let all = || vec![app("Taskbar", "0.3.32"), app("Update", "1.4.2"), app("Write", "0.1.3"), app("Index", "0.7.0")];
        let ids = |v: Vec<ReadyApp>| v.into_iter().map(|a| a.app).collect::<Vec<_>>();
        assert_eq!(ids(offered(all(), |id| id != "Index")), ["Taskbar", "Write"], "apps that aren't there don't show up");
        assert!(offered(all(), |_| false).is_empty(), "nothing without the helper");
    }

    #[test]
    fn the_taskbar_comes_after_the_others() {
        let (others, own) = split(&[app("Taskbar", "0.3.32"), app("Write", "0.1.3")]);
        assert_eq!((others.len(), others[0].app.as_str(), own), (1, "Write", true));
        assert!(!split(&[app("Write", "0.1.3")]).1);
        assert!(!install_own(&[app("Write", "0.1.3")]));
    }

    #[test]
    fn the_click_is_marked_for_the_helper() {
        assert_eq!(arguments("Write", std::path::Path::new(r"C:\Cosmos\GalaxyWrite")), ["--apply", "Write", r"C:\Cosmos\GalaxyWrite", "--from-nowbar"]);
    }

    #[test]
    fn the_helpers_answer_becomes_a_message() {
        let w = app("Write", "0.1.3");
        assert_eq!(outcome(&w, true, ""), done(true, "Cosmos Write 0.1.3 is installed", ""));
        assert_eq!(outcome(&w, false, "noise\nClose Cosmos Write first, then click Install again.\r\n\n"), done(false, "Cosmos Write wasn't updated", "Close Cosmos Write first, then click Install again."));
        assert_eq!(outcome(&w, false, "  "), done(false, "Cosmos Write wasn't updated", "The updater gave no reason."));
    }

    #[test]
    fn the_now_bar_shows_offer_work_and_result() {
        let ready = [app("Write", "0.1.3")];
        let (id, title, text, install) = { let i = item(&ready, &Run::default()).unwrap(); (i.id, i.title, i.text, i.install) };
        assert_eq!((id.as_str(), title.as_str(), text.as_str(), install), ("updates:ready:Write 0.1.3", "Updates ready (1)", "Cosmos Write 0.1.3", Some("Install")));
        assert!(item(&[], &Run::default()).is_none());

        let busy = item(&ready, &Run { busy: Some("Cosmos Write 0.1.3".into()), ..Default::default() }).unwrap();
        assert_eq!((busy.title.as_str(), busy.install), ("Installing Cosmos Write 0.1.3\u{2026}", None), "no second click");

        let failed = Run { count: 1, done: vec![done(true, "A is installed", ""), done(false, "Cosmos Write wasn't updated", "Close it")], ..Default::default() };
        let i = item(&ready, &failed).unwrap();
        assert_eq!((i.title.as_str(), i.text.as_str(), i.install), ("Cosmos Write wasn't updated", "Close it", Some("Try again")));
        assert_eq!(item(&[], &failed).unwrap().install, None, "nothing left to try");
        assert_ne!(i.id, item(&ready, &Run { count: 2, ..failed }).unwrap().id, "a dismissed message doesn't hide the next one");

        let fine = Run { count: 1, done: vec![done(true, "Cosmos Write 0.1.3 is installed", "")], ..Default::default() };
        assert_eq!(item(&[], &fine).unwrap().title, "Cosmos Write 0.1.3 is installed");
    }

    /// The helper itself: its exit code and what it says on the error output.
    #[test]
    fn a_program_that_fails_is_reported() {
        let cmd = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("cmd.exe");
        let run = |line: &str| run_helper(&app("Write", "0.1.3"), &cmd, &["/c".into(), line.into()]);
        assert_eq!(run("exit 0"), done(true, "Cosmos Write 0.1.3 is installed", ""));
        assert_eq!(run("echo no 1>&2& exit 1"), done(false, "Cosmos Write wasn't updated", "no"));
        let missing = run_helper(&app("Write", "0.1.3"), std::path::Path::new(r"C:\nowhere\x.exe"), &[]);
        assert!(!missing.ok && !missing.text.is_empty());
    }
}
