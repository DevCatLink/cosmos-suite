//! What the setup does: install / modify / repair, and uninstall. Runs on a worker thread and
//! reports through `Progress`. Per-user only: the install folder (default
//! `%LOCALAPPDATA%\Programs\Cosmos Suite`), HKCU and the user's Start menu; never HKLM.
//!
//! Layout (the same as on the laptop, so every app finds its siblings and Cosmos Update finds them
//! all): `<root>\Galaxy<App>\Galaxy<App>.exe` + `libunwind.dll`, and `<root>\GalaxyStudioSetup.exe`
//! (this setup, for "Modify" and "Uninstall" in Windows Settings). App data stays where every app
//! keeps it: `%LOCALAPPDATA%\GalaxyStudio\<App>\`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::catalog::{self, APPS, EXTRAS};
use crate::payload;
use crate::sys::{self, RUN_KEY, SETUP_KEY, UNINSTALL_KEY};

pub const SETUP_EXE: &str = "GalaxyStudioSetup.exe";

#[derive(Clone, Debug)]
pub struct Plan {
    pub root: PathBuf,
    /// App ids to have installed afterwards (everything else in the catalogue is removed if present).
    pub apps: Vec<String>,
    pub extras: Vec<String>,
    pub replace_windows_taskbar: bool,
    pub taskbar_autostart: bool,
    pub background_updates: bool,
    pub desktop_shortcuts: bool,
    /// Cosmos Shell instead of Explorer from the next sign-in (needs Cosmos Taskbar).
    pub galaxy_shell: bool,
    /// Access code for the private downloads; empty = leave what is stored. Only handed to Galaxy
    /// Update (which encrypts it): never logged, never written by the setup.
    pub access_code: String,
}

/// 25 letters and digits; spaces and dashes don't count. Cosmos Update does the real check.
pub fn looks_like_code(s: &str) -> bool {
    let c: Vec<char> = s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    c.len() == 25 && c.iter().all(char::is_ascii_alphanumeric)
}

fn store_access_code(root: &Path, code: &str) -> Result<(), &'static str> {
    match sys::run_with_input(&exe_of(root, "Update"), &["--access-code", "set"], code.trim(), Duration::from_secs(20)) {
        Some(0) => Ok(()),
        Some(2) => Err("The access code has a typing mistake and wasn't saved. Enter it in Cosmos Update."),
        _ => Err("The access code couldn't be saved. Enter it in Cosmos Update."),
    }
}

#[derive(Default)]
pub struct Progress {
    pub frac: f32,
    pub step: String,
    pub log: Vec<String>,
    pub done: Option<Result<(), String>>,
}

pub type Shared = Arc<Mutex<Progress>>;

fn say(p: &Shared, step: &str) { let mut g = p.lock().unwrap(); g.step = step.to_string(); g.log.push(step.to_string()); }
fn note(p: &Shared, line: String) { p.lock().unwrap().log.push(line); }

// ---------------------------------------------------------------- what's installed

pub fn default_root() -> PathBuf { sys::env_dir("LOCALAPPDATA").join(r"Programs\Cosmos Suite") }

/// The existing install, if any (from the uninstall entry, which only this setup writes).
pub fn existing_root() -> Option<PathBuf> {
    sys::reg_string(UNINSTALL_KEY, "InstallLocation").map(PathBuf::from).filter(|p| p.join(SETUP_EXE).is_file() || p.is_dir())
}

pub fn exe_of(root: &Path, id: &str) -> PathBuf { root.join(catalog::stem(id)).join(format!("{}.exe", catalog::stem(id))) }
pub fn installed(root: &Path, id: &str) -> bool { exe_of(root, id).is_file() }

/// The options chosen last time (Modify starts from them).
pub fn last_option(name: &str, default: bool) -> bool {
    sys::reg_string(SETUP_KEY, name).map(|v| v == "1").unwrap_or(default)
}

/// What is set right now, for the options the apps can change too (None = can't tell).
#[derive(Default)]
pub struct Current { pub replace_windows_taskbar: Option<bool>, pub taskbar_autostart: Option<bool>, pub background_updates: Option<bool> }

pub fn current_options(root: &Path) -> Current {
    let run = |name: &str| sys::reg_string(RUN_KEY, name).is_some_and(|v| sys::inside(&v, root));
    let taskbar = installed(root, "Taskbar");
    Current {
        replace_windows_taskbar: std::fs::read(data_root().join(r"Taskbar\settings.json")).ok().filter(|_| taskbar)
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v["hide_windows_taskbar"].as_bool()),
        taskbar_autostart: taskbar.then(|| run("GalaxyTaskbar")),
        background_updates: installed(root, "Update").then(|| run("GalaxyStudio.Update")),
    }
}

/// Does `root` hold a Cosmos Suite install? (Guards every path that ends in deleting things.)
pub fn is_install(root: &Path) -> bool { root.parent().is_some() && !app_dirs(root).is_empty() }

/// The Cosmos app folders below `root`: `Galaxy<X>\Galaxy<X>.exe` (also apps Cosmos Update added later).
fn app_dirs(root: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(root) else { return vec![] };
    rd.flatten().map(|e| e.path()).filter(|d| {
        let n = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        n.starts_with("Galaxy") && (d.join(format!("{n}.exe")).is_file() || APPS.iter().any(|a| catalog::stem(a.id) == n))
    }).collect()
}

/// The version of an installed app, from its exe.
fn installed_version(root: &Path, id: &str) -> Option<String> {
    let exe = exe_of(root, id);
    let b = std::fs::read(&exe).ok()?;
    galaxy_update::exe_version::from_resource(&b).or_else(|| galaxy_update::exe_version::from_text(id, &b))
        // some exes don't say (Taskbar, Video, Display, Play): what was recorded when it was installed or last started
        .or_else(|| galaxy_update::lifecycle::installed(&galaxy_update::Paths::system(), id).filter(|i| i.exe == exe).map(|i| i.version))
}

fn data_root() -> PathBuf { galaxy_update::Paths::system().root }

// ---------------------------------------------------------------- settings files

/// Writer rules of the Settings change contract (SUITE.md): read the file again, change only our
/// keys through a JSON merge, write `<file>.tmp` and rename it over; never replace a file that
/// exists but doesn't parse.
fn merge_json(path: &Path, set: &[(&str, Value)], only_if_absent: bool) -> Result<(), String> {
    let mut v = match std::fs::read(path) {
        Ok(b) => serde_json::from_slice::<Value>(&b).map_err(|_| format!("{} isn't valid JSON: left as it is", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("{}: {e}", path.display())), // there, but unreadable: don't write over it
    };
    let Some(o) = v.as_object_mut() else { return Err(format!("{} isn't a JSON object: left as it is", path.display())) };
    for (k, val) in set {
        if only_if_absent && o.contains_key(*k) { continue; }
        o.insert(k.to_string(), val.clone());
    }
    if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
    galaxy_update::paths::write_atomic(path, &serde_json::to_vec_pretty(&v).unwrap_or_default()).map_err(|e| format!("{}: {e}", path.display()))
}

/// Cosmos Update's server settings: the laptop's defaults (same server, HTTPS: the desktop has no
/// SSH key and never publishes), plus whether the daily background check runs.
fn write_update_config(plan: &Plan) -> Result<(), String> {
    let p = galaxy_update::Paths::system();
    let defaults = serde_json::to_value(galaxy_update::Config::default()).unwrap_or_default();
    let mut set: Vec<(&str, Value)> = defaults.as_object().map(|o| o.iter().map(|(k, v)| (k.as_str(), v.clone())).collect()).unwrap_or_default();
    // keep whatever is already there (Server settings changed by hand), only fill gaps…
    merge_json(&p.config(), &set, true)?;
    // …except the one switch this setup asked about
    set.clear();
    set.push(("auto", json!(plan.background_updates)));
    merge_json(&p.config(), &set, false)?;
    // the Cosmos Update window turns the background checker on at its first start unless this says
    // the default was applied: respect the choice made here
    merge_json(&galaxy_update::status::dir(&p).join("settings.json"), &[("background_default_applied", json!(true))], false)?;
    merge_json(&galaxy_update::status::dir(&p).join("settings.json"), &[("start_menu", json!(true))], true)
}

// ---------------------------------------------------------------- install / modify / repair

pub fn run_install(plan: Plan, p: Shared) {
    // Cosmos Shell is this session's shell right now (closing it is part of the update)
    let live = shell_is_ours(&plan.root) && !sys::explorer_is_shell();
    let r = install(&plan, &p);
    // Cosmos Shell was the running shell and had to close: don't leave the session without one
    // (0.3.4.7 and later hand over to Explorer themselves when asked to quit)
    if live && !sys::explorer_is_shell() {
        let tb = exe_of(&plan.root, "Taskbar");
        // (the guard starts the taskbar, and Explorer if that fails; older versions have none)
        let guard = tb.with_file_name("GalaxyShellGuard.exe");
        if tb.is_file() && shell_is_ours(&plan.root) { sys::launch(if guard.is_file() { &guard } else { &tb }, &["--shell"]); } else { sys::start_explorer_shell(); }
    }
    let mut g = p.lock().unwrap();
    if let Err(e) = &r { g.log.push(format!("Failed: {e}")); }
    g.frac = 1.0;
    g.done = Some(r);
}

/// Lets the user finish in the apps that are open: asks them to close and waits while one still
/// shows a window (it asks about unsaved work). Stops before anything has changed if one stays open.
fn close_open_apps(root: &Path, p: &Shared) -> Result<(), String> {
    // the shell parts have windows all the time; they are closed later on
    let open = || -> Vec<(u32, String)> {
        sys::apps_with_windows(root).into_iter().filter_map(|(pid, path)| {
            let stem = Path::new(&path).file_stem()?.to_string_lossy().into_owned();
            (!["GalaxyTaskbar", "GalaxyShellGuard", "GalaxyDesktop"].contains(&stem.as_str())).then(|| (pid, catalog::display_name(stem.trim_start_matches("Galaxy"))))
        }).collect()
    };
    // (Cosmos Record, or Cosmos Taskbar running it, refreshes this file every second while it records)
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let recording = std::fs::read(data_root().join(r"live\Record.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["updated"].as_u64()).is_some_and(|t| now.saturating_sub(t) < 30_000);
    if recording { return Err("Cosmos Record is recording. Stop the recording first, then run this again. Nothing was changed.".into()); }
    let running = open();
    if running.is_empty() { return Ok(()); }
    say(p, "Closing Cosmos apps…");
    for (pid, _) in &running { sys::ask_to_close(*pid); }
    let t = std::time::Instant::now();
    let mut told = false;
    loop {
        let left = open();
        if left.is_empty() { return Ok(()); }
        let mut names: Vec<String> = left.into_iter().map(|(_, n)| n).collect();
        names.dedup();
        let names = names.join(", ");
        if t.elapsed() > Duration::from_secs(120) { return Err(format!("Still open: {names}. Save your work and close it, then run this again. Nothing was changed.")); }
        if !told && t.elapsed() > Duration::from_secs(6) { say(p, &format!("Still open: {names}. Save your work and close it to continue.")); told = true; }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn install(plan: &Plan, p: &Shared) -> Result<(), String> {
    let root = &plan.root;
    std::fs::create_dir_all(root).map_err(|e| format!("Couldn't create {}: {e}", root.display()))?;
    let _com = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };

    let todo_size: u64 = plan.apps.iter().filter_map(|id| payload::app(id)).chain(plan.extras.iter().filter_map(|id| payload::extra(id))).map(|e| e.ulen).sum();
    // (every file is written next to the one it replaces, so an update needs the space again)
    let need = todo_size + (200 << 20);
    if let Some(free) = sys::free_bytes(root) && free < need {
        return Err(format!("Not enough space: {} MB needed, {} MB free on this drive. Nothing was changed.", need >> 20, free >> 20));
    }
    close_open_apps(root, p)?;

    quit_writing_helper(root);
    // 1. anything of ours that runs must close first (Modify/Repair)
    if !sys::processes_in(root).is_empty() {
        say(p, "Closing Cosmos apps…");
        // the taskbar hands the Windows taskbar back itself when asked to quit
        let tb = exe_of(root, "Taskbar");
        if tb.is_file() { sys::run_wait(&tb, &["--quit"], Duration::from_secs(8)); }
        for n in sys::close_apps(root, Duration::from_secs(6)) { note(p, format!("  ended {n}")); }
    }

    // 2. unpack the chosen apps
    // (Modify runs the setup copy from the first install: never put its older apps over ones Cosmos Update has updated since)
    let mut todo: Vec<&payload::Entry> = plan.apps.iter().filter_map(|id| payload::app(id)).collect();
    todo.retain(|e| match installed_version(root, &e.id) {
        Some(v) if galaxy_update::version::newer(&v, &e.version) => { note(p, format!("  {} {v} is newer than this setup's {}: kept", catalog::display_name(&e.id), e.version)); false }
        _ => true,
    });
    let extras: Vec<(&payload::Entry, &catalog::ExtraDef)> = plan.extras.iter()
        .filter_map(|id| Some((payload::extra(id)?, EXTRAS.iter().find(|x| x.id == id)?)))
        .filter(|(_, x)| plan.apps.iter().any(|a| a == x.app)).collect();
    let total: u64 = todo.iter().map(|e| e.ulen).chain(extras.iter().map(|(e, _)| e.ulen)).sum::<u64>().max(1);
    let mut done = 0u64;
    for e in &todo {
        say(p, &format!("Installing {} {}…", catalog::display_name(&e.id), e.version));
        let dest = root.join(catalog::stem(&e.id));
        let base = done;
        let mut got = 0u64;
        payload::unpack(e, &dest, |n| { got += n; p.lock().unwrap().frac = 0.9 * (base + got) as f32 / total as f32; })?;
        galaxy_update::lifecycle::record_installed(&galaxy_update::Paths::system(), &e.id, &e.version, &exe_of(root, &e.id));
        done += e.ulen;
    }
    for (e, x) in &extras {
        say(p, &format!("Installing {}…", x.label));
        let base = done;
        let mut got = 0u64;
        payload::unpack(e, &data_root().join(x.dest), |n| { got += n; p.lock().unwrap().frac = 0.9 * (base + got) as f32 / total as f32; })?;
        done += e.ulen;
    }

    // 3. apps that were unticked go (an app this setup doesn't carry couldn't be ticked: it stays)
    for a in APPS.iter().filter(|a| payload::app(a.id).is_some() && !plan.apps.iter().any(|x| x == a.id) && installed(root, a.id)) {
        say(p, &format!("Removing {}…", catalog::display_name(a.id)));
        let dir = root.join(catalog::stem(a.id));
        remove_run_entries(&dir, p);
        remove_registrations(&dir, Some(a.id), p);
        if a.id == "Chat" { remove_models(p); }
        if !remove_app_files(root, a.id) { note(p, format!("  couldn't remove everything in {}", dir.display())); }
    }

    // 4. this setup, for Modify / Uninstall
    say(p, "Registering Cosmos Suite…");
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let copy = root.join(SETUP_EXE);
    if !same_file(&me, &copy) {
        let tmp = root.join(format!("{SETUP_EXE}.setup-new"));
        std::fs::copy(&me, &tmp).and_then(|_| std::fs::rename(&tmp, &copy)).map_err(|e| format!("{}: {e}", copy.display()))?;
    }

    // 5. Start menu and desktop
    shortcuts(plan, p);

    // 6. sign-in entries and the apps' settings
    let tb = exe_of(root, "Taskbar");
    let has = |id: &str| wanted(plan, id);
    if has("Taskbar") && plan.taskbar_autostart { sys::reg_set_string(RUN_KEY, "GalaxyTaskbar", &format!("\"{}\"", tb.display())); } else { sys::reg_delete_value(RUN_KEY, "GalaxyTaskbar"); }
    if has("Taskbar") {
        let f = data_root().join(r"Taskbar\settings.json");
        if let Err(e) = merge_json(&f, &[("hide_windows_taskbar", json!(plan.replace_windows_taskbar))], false) { note(p, format!("  {e}")); }
    }
    // Cosmos Shell: the taskbar's own switch, so its undo file and "Restore Windows shell" shortcuts are made
    let want_shell = plan.galaxy_shell && has("Taskbar") && tb.is_file();
    if want_shell && !shell_is_ours(root) {
        say(p, "Switching on Cosmos Shell…");
        sys::run_wait(&tb, &["--enable-shell"], Duration::from_secs(15));
        if !shell_is_ours(root) { note(p, "  Cosmos Shell couldn't be switched on; Explorer stays. You can switch it on in Cosmos Taskbar's settings.".into()); }
    } else if !want_shell && give_back_shell(root) { note(p, "  Explorer is the Windows shell again from the next sign-in".into()); }
    let upd = exe_of(root, "Update");
    if plan.background_updates && upd.is_file() { sys::reg_set_string(RUN_KEY, "GalaxyStudio.Update", &format!("\"{}\" --tray", upd.display())); } else { sys::reg_delete_value(RUN_KEY, "GalaxyStudio.Update"); }
    // (a damaged settings file is Cosmos Update's to sort out: no reason to stop here)
    if let Err(e) = write_update_config(plan) { note(p, format!("  {e}")); }

    // 7. Windows Settings → Apps: "Cosmos Suite", Modify and Uninstall
    let size_kb: u64 = plan.apps.iter().filter_map(|id| payload::app(id)).map(|e| e.ulen).sum::<u64>() / 1024 + me.metadata().map(|m| m.len() / 1024).unwrap_or(0);
    let q = |s: &Path| format!("\"{}\"", s.display());
    sys::reg_set_string(UNINSTALL_KEY, "DisplayName", "Cosmos Suite");
    sys::reg_set_string(UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    sys::reg_set_string(UNINSTALL_KEY, "Publisher", "Cosmos Suite");
    sys::reg_set_string(UNINSTALL_KEY, "DisplayIcon", &format!("{},0", copy.display()));
    sys::reg_set_string(UNINSTALL_KEY, "InstallLocation", &root.display().to_string());
    sys::reg_set_string(UNINSTALL_KEY, "UninstallString", &format!("{} --uninstall", q(&copy)));
    sys::reg_set_string(UNINSTALL_KEY, "ModifyPath", &q(&copy));
    sys::reg_set_string(UNINSTALL_KEY, "InstallDate", &sys::today());
    sys::reg_set_dword(UNINSTALL_KEY, "EstimatedSize", size_kb.min(u32::MAX as u64) as u32);
    sys::reg_set_dword(UNINSTALL_KEY, "NoRepair", 1);
    // what Modify starts from next time
    sys::reg_set_string(SETUP_KEY, "Apps", &plan.apps.join(","));
    sys::reg_set_string(SETUP_KEY, "Extras", &plan.extras.join(","));
    for (k, v) in [("ReplaceWindowsTaskbar", plan.replace_windows_taskbar), ("TaskbarAutostart", plan.taskbar_autostart),
                   ("BackgroundUpdates", plan.background_updates), ("DesktopShortcuts", plan.desktop_shortcuts)] {
        sys::reg_set_string(SETUP_KEY, k, if v { "1" } else { "0" });
    }
    sys::assoc_changed();
    let code_note = (!plan.access_code.trim().is_empty() && upd.is_file()).then(|| store_access_code(root, &plan.access_code));
    let mut g = p.lock().unwrap();
    g.step = "Done".into();
    match code_note {
        Some(Ok(())) => g.log.push("The access code for updates is saved.".into()),
        Some(Err(e)) => g.log.push(e.into()),
        None => {}
    }
    g.log.push(format!("Cosmos Suite is installed in {}.", root.display()));
    Ok(())
}

/// Should this app be there afterwards: ticked, or installed and not offered by this setup.
fn wanted(plan: &Plan, id: &str) -> bool {
    plan.apps.iter().any(|a| a == id) || (payload::app(id).is_none() && installed(&plan.root, id))
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) { (Ok(x), Ok(y)) => x == y, _ => false }
}

fn shortcuts(plan: &Plan, p: &Shared) {
    let sm = sys::start_menu_dir();
    let desk = sys::desktop_dir();
    let _ = std::fs::create_dir_all(&sm);
    for a in APPS {
        let name = format!("{}.lnk", catalog::display_name(a.id));
        let exe = exe_of(&plan.root, a.id);
        let want = wanted(plan, a.id) && exe.is_file();
        let aumid = a.aumid.then(|| format!("GalaxyStudio.{}", a.id));
        let desc = format!("{} (Cosmos Suite)", catalog::display_name(a.id));
        let lnk = sm.join(&name);
        // a keyboard shortcut lives in the Start menu entry (Cosmos Tasks' Ctrl+Alt+T): keep it, also from the old folder
        let old: Vec<PathBuf> = sys::old_start_menu_dirs().iter().flat_map(|d| catalog::old_names(a.id).into_iter().map(|n| d.join(format!("{n}.lnk")))).collect();
        let hotkey = std::iter::once(&lnk).chain(&old).filter(|l| l.exists() && sys::inside(&sys::shortcut_target(l), &plan.root)).map(|l| sys::shortcut_hotkey(l)).find(|k| *k != 0).unwrap_or(0);
        if want && a.start_entry {
            if let Err(e) = sys::shortcut(&lnk, &exe, &desc, aumid.as_deref(), hotkey) { note(p, format!("  {e}")); }
        } else if lnk.exists() { sys::remove_file_notify(&lnk); }
        // desktop: only our own shortcuts (pointing into the install folder) are ever touched
        let dl = desk.join(&name);
        if want && a.desktop_icon && plan.desktop_shortcuts {
            if let Err(e) = sys::shortcut(&dl, &exe, &desc, aumid.as_deref(), 0) { note(p, format!("  {e}")); }
        } else if dl.exists() && sys::inside(&sys::shortcut_target(&dl), &plan.root) { sys::remove_file_notify(&dl); }
        for l in old { remove_our_shortcut(&l, &plan.root); }
        for n in catalog::old_names(a.id) { remove_our_shortcut(&desk.join(format!("{n}.lnk")), &plan.root); }
    }
    for d in sys::old_start_menu_dirs() { clear_start_folder(&d, &plan.root); }
}

/// Removes a shortcut only if it points into the install folder.
fn remove_our_shortcut(l: &Path, root: &Path) {
    if l.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) && l.exists() && sys::inside(&sys::shortcut_target(l), root) { sys::remove_file_notify(l); }
}

/// Our shortcuts out of a Start menu folder, and the folder too once it's empty.
fn clear_start_folder(dir: &Path, root: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) { for e in rd.flatten() { remove_our_shortcut(&e.path(), root); } }
    let _ = std::fs::remove_dir(dir);
}

/// Cosmos AI's writing helper has no window to close: it is asked to quit, so it can unload its model.
fn quit_writing_helper(root: &Path) {
    let exe = root.join(r"GalaxyChat\GalaxyAI.exe");
    if sys::processes_in(root).iter().any(|(_, path)| path.to_lowercase().ends_with(r"\galaxyai.exe")) { sys::run_wait(&exe, &["--quit"], Duration::from_secs(8)); }
}

/// The writing helper's language model (2.6 GB): not the user's data, Cosmos AI downloads it again.
fn remove_models(p: &Shared) {
    let d = data_root().join(r"Chat\models");
    if d.is_dir() && std::fs::remove_dir_all(&d).is_ok() { note(p, "  Cosmos AI's language model".into()); }
}

fn remove_app_files(root: &Path, id: &str) -> bool {
    // what the shell parts changed in Windows goes back before their exe does
    if id == "Taskbar" { give_back_shell(root); sys::start_explorer_shell(); }
    let undo: &[&str] = match id { "Taskbar" | "Desktop" => &["--restore"], _ => &[] };
    if !undo.is_empty() { sys::run_wait(&exe_of(root, id), undo, Duration::from_secs(10)); }
    let dir = root.join(catalog::stem(id));
    for _ in 0..10 {
        if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() { return true; }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

/// Is Cosmos Taskbar (from this install) set as the Windows shell?
pub fn shell_is_ours(root: &Path) -> bool {
    sys::reg_string(sys::WINLOGON_KEY, "Shell").is_some_and(|v| v.contains("--shell") && sys::inside(&v, root))
}

/// Cosmos Shell (Cosmos Taskbar as the Windows shell) writes HKCU Winlogon\Shell. Undo it here, the
/// way its shellmode.rs does, so a missing or broken taskbar exe can't leave a sign-in without a shell.
fn give_back_shell(root: &Path) -> bool {
    let mut undone = false;
    if shell_is_ours(root) {
        let undo = data_root().join(r"Taskbar\undo.json");
        let undo_data = std::fs::read(&undo).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        // Windows' background colour, which Cosmos Shell makes black (unless it was changed since)
        const COLORS: &str = r"Control Panel\Colors";
        if let Some(old) = undo_data.as_ref().and_then(|u| u["background"].as_str()) && sys::reg_string(COLORS, "Background").as_deref() == Some("0 0 0") {
            sys::reg_set_string(COLORS, "Background", old);
        }
        let prev = undo_data.filter(|u| u["shell_existed"] == json!(true))
            .and_then(|u| u["shell_value"].as_str().map(str::to_string)).filter(|v| !v.is_empty() && !v.contains("--shell"));
        match prev { Some(v) => sys::reg_set_string(sys::WINLOGON_KEY, "Shell", &v), None => sys::reg_delete_value(sys::WINLOGON_KEY, "Shell") }
        let _ = std::fs::remove_file(&undo);
        undone = true;
    }
    for d in [sys::desktop_dir(), sys::env_dir("USERPROFILE").join("Desktop"), sys::env_dir("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs")] {
        let l = d.join("Restore Windows shell.lnk");
        if l.exists() && sys::inside(&sys::shortcut_target(&l), root) { sys::remove_file_notify(&l); }
    }
    undone
}

// ---------------------------------------------------------------- uninstall

pub fn run_uninstall(root: PathBuf, keep_data: bool, p: Shared) {
    let r = uninstall(&root, keep_data, &p);
    let mut g = p.lock().unwrap();
    if let Err(e) = &r { g.log.push(format!("Failed: {e}")); }
    g.frac = 1.0;
    g.done = Some(r);
}

fn uninstall(root: &Path, keep_data: bool, p: &Shared) -> Result<(), String> {
    let _com = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
    close_open_apps(root, p)?;
    // 1. Windows' own taskbar and desktop icons back first, while the apps that hid them still exist
    say(p, "Giving Windows its taskbar and desktop icons back…");
    // (first of all the Windows shell: with Cosmos Shell on, the next sign-in would start a deleted exe)
    if give_back_shell(root) { note(p, "  Explorer is the Windows shell again".into()); }
    let tb = exe_of(root, "Taskbar");
    if tb.is_file() { sys::run_wait(&tb, &["--restore"], Duration::from_secs(10)); }
    let dk = exe_of(root, "Desktop");
    if dk.is_file() { sys::run_wait(&dk, &["--restore"], Duration::from_secs(10)); }
    p.lock().unwrap().frac = 0.15;

    say(p, "Closing Cosmos apps…");
    quit_writing_helper(root);
    if tb.is_file() { sys::run_wait(&tb, &["--quit"], Duration::from_secs(8)); }
    for n in sys::close_apps(root, Duration::from_secs(6)) { note(p, format!("  ended {n}")); }
    if !sys::start_explorer_shell() { note(p, "  Windows' taskbar comes back at the next sign-in".into()); }
    p.lock().unwrap().frac = 0.3;

    // 2. everything that starts our apps: sign-in entries, shortcuts, file types and links
    say(p, "Removing shortcuts and sign-in entries…");
    remove_run_entries(root, p);
    let sm = sys::start_menu_dir();
    for a in APPS { let l = sm.join(format!("{}.lnk", catalog::display_name(a.id))); if l.exists() { sys::remove_file_notify(&l); } }
    // any other shortcut that points into the install (apps added later, the folder's old name)
    clear_start_folder(&sm, root);
    for d in sys::old_start_menu_dirs() { clear_start_folder(&d, root); }
    if let Ok(rd) = std::fs::read_dir(sys::desktop_dir()) { for e in rd.flatten() { remove_our_shortcut(&e.path(), root); } }
    p.lock().unwrap().frac = 0.45;
    say(p, "Removing file types and default-app entries…");
    remove_registrations(root, None, p);
    p.lock().unwrap().frac = 0.6;

    // 3. the files
    say(p, "Removing the apps…");
    let me = std::env::current_exe().ok();
    for _ in 0..10 {
        // only what's ours: the folder may have been chosen by hand and hold other things too
        for d in app_dirs(root) { let _ = std::fs::remove_dir_all(d); }
        for f in [SETUP_EXE.to_string(), format!("{SETUP_EXE}.setup-new")] { let _ = std::fs::remove_file(root.join(f)); }
        let _ = std::fs::remove_dir(root); // goes only when empty
        if app_dirs(root).is_empty() && !root.join(SETUP_EXE).exists() { break; }
        std::thread::sleep(Duration::from_millis(400));
    }
    if !app_dirs(root).is_empty() {
        // a file we can't delete (still open): name it, so it is clear what's left
        let left: Vec<String> = app_dirs(root).iter().flat_map(|d| walk(d)).filter(|f| me.as_ref() != Some(f)).take(3).map(|f| f.display().to_string()).collect();
        if !left.is_empty() { note(p, format!("  couldn't remove: {}", left.join(", "))); }
    }
    p.lock().unwrap().frac = 0.85;

    remove_models(p);
    // 4. app data, only if asked
    if !keep_data {
        say(p, "Removing settings and app data…");
        let d = data_root();
        // the key that signs updates exists only on the publishing PC and can't be made again
        let key = d.join(r"Publish\signing.key").exists();
        if key {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten().filter(|e| !e.file_name().eq_ignore_ascii_case("Publish")) {
                let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
            }
            note(p, format!("  kept the update signing key in {}", d.join("Publish").display()));
        }
        for _ in 0..if key { 0 } else { 5 } { if std::fs::remove_dir_all(&d).is_ok() || !d.exists() { break; } std::thread::sleep(Duration::from_millis(400)); }
        sys::reg_delete_tree(r"Software\GalaxyStudio");
    } else {
        sys::reg_delete_tree(SETUP_KEY);
    }
    sys::reg_delete_tree(UNINSTALL_KEY);
    sys::assoc_changed();
    let mut g = p.lock().unwrap();
    g.step = "Done".into();
    g.log.push(if keep_data { format!("Cosmos Suite was removed. Your settings stay in {}.", data_root().display()) } else { "Cosmos Suite and its data were removed.".into() });
    Ok(())
}

fn walk(d: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { out.extend(walk(&p)); } else { out.push(p); }
        }
    }
    out
}

/// Everything that starts an exe below `dir` at sign-in.
fn remove_run_entries(dir: &Path, p: &Shared) {
    for (name, data) in sys::reg_values(RUN_KEY) {
        if sys::inside(&data, dir) { sys::reg_delete_value(RUN_KEY, &name); note(p, format!("  sign-in entry {name}")); }
    }
}

/// What the apps registered for themselves (SUITE.md "Default apps"), HKCU only: ProgIDs and
/// protocols, their OpenWithProgids entries, Capabilities + RegisteredApplications, menu entries for
/// files and folders, and the toast AppUserModelIds. `dir` is the install folder, or one app's
/// folder together with its id. An entry is ours if its command runs an exe below `dir`.
fn remove_registrations(dir: &Path, only: Option<&str>, p: &Shared) {
    const CLASSES: &str = r"Software\Classes";
    let runs_ours = |key: &str| sys::reg_string(&format!(r"{CLASSES}\{key}\shell\open\command"), "").is_some_and(|c| sys::inside(&c, dir));
    let prefix = match only { Some(id) => format!("GalaxyStudio.{id}."), None => "GalaxyStudio.".into() };
    // Capabilities first: they list the extensions whose OpenWithProgids we have to clean
    let mut progids: Vec<String> = vec![];
    for (name, cap) in sys::reg_values(r"Software\RegisteredApplications") {
        let files = sys::reg_values(&format!(r"{cap}\FileAssociations"));
        let links = sys::reg_values(&format!(r"{cap}\URLAssociations"));
        // (other makers have apps called "Galaxy …" too)
        if !files.iter().chain(&links).any(|(_, id)| id.starts_with(&prefix) || runs_ours(id)) { continue; }
        for (ext, id) in &files { sys::reg_delete_value(&format!(r"{CLASSES}\{ext}\OpenWithProgids"), id); }
        progids.extend(files.into_iter().chain(links).map(|(_, id)| id));
        sys::reg_delete_value(r"Software\RegisteredApplications", &name);
        // `Software\<App>\Capabilities`: drop the Capabilities key (the app's own settings key may live above it)
        if cap.starts_with(r"Software\") && cap.ends_with(r"\Capabilities") { sys::reg_delete_tree(&cap); }
        note(p, format!("  default-app entry {name}"));
    }
    // menu entries: "Open in Cosmos Files" on folders and drives, "Send with Cosmos Share" on files
    for class in ["*", "Directory", "Drive", r"Directory\Background", "Folder"] {
        let shell = format!(r"{CLASSES}\{class}\shell");
        for verb in sys::reg_subkeys(&shell) {
            if !sys::reg_string(&format!(r"{shell}\{verb}\command"), "").is_some_and(|c| sys::inside(&c, dir)) { continue; }
            // Cosmos Files can be what a double-click on a folder opens: put back what was there before,
            // or no folder would open any more ("-" = nothing, so Explorer)
            if sys::reg_string(&shell, "").is_some_and(|d| d.eq_ignore_ascii_case(&verb)) {
                match sys::reg_string(FILES_KEY, &format!("Prev{class}Shell")).filter(|v| v != "-" && !v.eq_ignore_ascii_case(&verb)) {
                    Some(before) => sys::reg_set_string(&shell, "", &before),
                    None => sys::reg_delete_value(&shell, ""),
                }
                sys::reg_delete_value(FILES_KEY, &format!("Prev{class}Shell"));
            }
            sys::reg_delete_tree(&format!(r"{shell}\{verb}"));
            note(p, format!("  menu entry {verb}"));
        }
    }
    for k in sys::reg_subkeys(CLASSES) {
        // (Windows' own classes hold other programs' entries too: never as a whole)
        let shared = k.starts_with('.') || ["*", "Directory", "Drive", "Folder", "Applications", "AppUserModelId", "CLSID", "Local Settings"].iter().any(|s| k.eq_ignore_ascii_case(s));
        if !shared && (k.starts_with(&prefix) || progids.contains(&k) || runs_ours(&k)) { sys::reg_delete_tree(&format!(r"{CLASSES}\{k}")); }
    }
    for a in APPS.iter().filter(|a| only.is_none_or(|id| id == a.id)) {
        sys::reg_delete_tree(&format!(r"{CLASSES}\Applications\{}.exe", catalog::stem(a.id)));
        sys::reg_delete_tree(&format!(r"{CLASSES}\AppUserModelId\GalaxyStudio.{}", a.id));
    }
    if only.is_none() {
        for k in sys::reg_subkeys(&format!(r"{CLASSES}\AppUserModelId")) {
            if k.starts_with("GalaxyStudio.") { sys::reg_delete_tree(&format!(r"{CLASSES}\AppUserModelId\{k}")); }
        }
    }
}

/// Where Cosmos Files remembers what opened folders before it did.
const FILES_KEY: &str = r"Software\GalaxyStudio\Files";

/// Uninstall runs from a copy in %TEMP% (an exe can't delete its own folder); that copy removes
/// itself a few seconds after it exits.
pub fn delete_self_later() {
    use std::os::windows::process::CommandExt;
    let Ok(me) = std::env::current_exe() else { return };
    // raw: cmd doesn't understand the \" that `arg` would write around the path
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/d /s /c \"ping -n 4 127.0.0.1 >nul & del /f /q \"{}\"\"", me.display()))
        .creation_flags(sys::CREATE_NO_WINDOW).spawn();
}
