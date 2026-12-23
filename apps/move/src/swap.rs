//! The Cosmos apps' settings change places at the very end. While files are copied they collect in a
//! folder of their own, so the apps on this laptop can stay open; then the apps are closed for a
//! moment, the settings that were here step aside, and the ones that arrived take their place.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::model::Shared;
use crate::sys;

/// In a finished settings folder: it came from the old laptop.
/// (1.0.0 wrote "moved-from.txt" when it began, so that one says nothing about the end.)
pub const MARKER: &str = "move-finished.txt";

/// Where the settings wait until everything is there.
pub fn arriving() -> PathBuf { sys::data_root().with_file_name("GalaxyStudio arriving") }

/// An app that was closed for the swap, to be opened again.
pub struct Closed { exe: PathBuf, window: bool }

/// Puts the arrived settings in place. None = the window was closed meanwhile; the next run goes on here.
/// `suite` = the settings were part of this run. If not, a half-filled folder of an earlier run keeps waiting.
pub fn settle(sh: &Shared, old_pc: &str, suite: bool) -> Option<Vec<Closed>> {
    let (data, new) = (sys::data_root(), arriving());
    if !suite || !new.is_dir() { return Some(vec![]); }
    unfinished(&new);
    // a second run that brought nothing new: the apps can stay as they are
    if sys::data_root().join(MARKER).exists() && walk(&new).iter().all(|x| x.1) { let _ = std::fs::remove_dir_all(&new); return Some(vec![]); }
    let mut closed = vec![];
    let shell = sys::galaxy_shell_on() && !sys::runs("explorer.exe");
    if !close_apps(sh, &mut closed) { reopen(&closed); return None; }
    sh.with(|s| { s.open_apps.clear(); s.status = "Putting the Cosmos apps' settings in place…".into(); });

    let aside = data.with_file_name(format!("GalaxyStudio before the move {}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())));
    let first = !data.join(MARKER).exists();
    let _ = std::fs::write(new.join(MARKER), old_pc);
    if first {
        // Explorer may start some of the apps again while Cosmos Shell hands over: then they are closed once more
        let end = Instant::now() + Duration::from_secs(40);
        let mut n = 0;
        let swapped = loop {
            if data.exists() {
                let to = if n == 0 { aside.clone() } else { data.with_file_name(format!("{} ({})", aside.file_name().unwrap().to_string_lossy(), n + 1)) };
                if std::fs::rename(&data, &to).is_ok() { n += 1; }
            }
            if !data.exists() && std::fs::rename(&new, &data).is_ok() { break true; }
            if Instant::now() > end { break false; }
            std::thread::sleep(Duration::from_millis(300));
            if !close_apps(sh, &mut closed) { reopen(&closed); return None; }
        };
        // one that started in that moment still has the old settings in its memory
        if swapped { for (pid, _) in sys::galaxy_apps() { sys::end(pid); } }
        if !swapped { merge(sh, &new, &data, Some(&aside)); }
        if aside.is_dir() {
            keep_own(&aside, &data);
            sh.with(|s| s.log.push(format!("The Cosmos apps' settings that were on this laptop are kept in {}.", aside.display())));
        }
    } else {
        merge(sh, &new, &data, None);
    }
    if shell { sh.with(|s| s.log.push("Cosmos Shell comes back when you sign in the next time. Until then Windows' own desktop is behind Cosmos Taskbar.".into())); }
    Some(closed)
}

/// Pieces of files that were never finished (and changed on the old laptop since).
fn unfinished(dir: &Path) { for (p, d) in walk(dir) { if !d && p.to_string_lossy().ends_with(".gmpart") { let _ = std::fs::remove_file(sys::long(&p)); } } }

/// Everything below `dir` as (path, is a folder), folders before what is in them.
fn walk(dir: &Path) -> Vec<(PathBuf, bool)> {
    let (mut out, mut todo) = (vec![], vec![dir.to_path_buf()]);
    while let Some(d) = todo.pop() {
        for e in sys::list(&d).unwrap_or_default() {
            if e.is_link() { continue; }
            let p = d.join(&e.name);
            if e.is_dir() { todo.push(p.clone()); }
            out.push((p, e.is_dir()));
        }
    }
    out
}

/// File by file, for a second run or when something keeps the folder itself open.
fn merge(sh: &Shared, new: &Path, data: &Path, aside: Option<&Path>) {
    for (p, dir) in walk(new) {
        let rel = p.strip_prefix(new).unwrap();
        let to = data.join(rel);
        if dir { let _ = std::fs::create_dir_all(sys::long(&to)); continue; }
        if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(sys::long(d)); }
        if let Some(a) = aside.filter(|_| to.is_file()) {
            let a = a.join(rel);
            let kept = a.parent().is_some_and(|d| std::fs::create_dir_all(sys::long(d)).is_ok()) && std::fs::copy(sys::long(&to), sys::long(&a)).is_ok();
            if !kept { sh.problem(format!("{} stayed as it was: it couldn't be saved first.", to.display())); continue; }
        }
        sys::set_attrs(&to, 0);
        let mut r = std::fs::rename(sys::long(&p), sys::long(&to));
        for _ in 0..10 { if r.is_ok() { break; } std::thread::sleep(Duration::from_millis(300)); r = std::fs::rename(sys::long(&p), sys::long(&to)); }
        if let Err(e) = r { sh.problem(format!("{}: {e}. The arrived file is in {}.", to.display(), new.display())); }
    }
    // only folders are left, unless something above failed
    let mut dirs: Vec<PathBuf> = walk(new).into_iter().filter(|x| x.1).map(|x| x.0).collect();
    dirs.sort_by_key(|d| std::cmp::Reverse(d.as_os_str().len()));
    for d in dirs.iter().map(PathBuf::as_path).chain([new]) { let _ = std::fs::remove_dir(sys::long(d)); }
}

/// What belongs to this laptop and not to the old one: how to undo changes to this Windows, the
/// updater's records, web sign-ins made here, models already downloaded. The old laptop left its own behind.
fn keep_own(aside: &Path, data: &Path) {
    let mut done: Vec<PathBuf> = vec![];
    for (p, dir) in walk(aside) {
        if done.iter().any(|d| p.starts_with(d)) { continue; }
        let rel = p.strip_prefix(aside).unwrap();
        let l = rel.to_string_lossy().to_lowercase();
        let to = data.join(rel);
        let model = dir && rel.parent().and_then(Path::file_name).is_some_and(|n| n.eq_ignore_ascii_case("models"));
        let start = l == r"taskbar\startup-session.txt"; // which programs this sign-in has started already
        if !(own(&l) || model || start) { continue; }
        if dir { done.push(p.clone()); }
        if to.exists() && !start { continue; }
        if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(sys::long(d)); }
        // (folders can be large; they move, small files are copied)
        let _ = if dir { std::fs::rename(sys::long(&p), sys::long(&to)) } else { std::fs::copy(sys::long(&p), sys::long(&to)).map(|_| ()) };
    }
    shell_switch(&data.join(r"Taskbar\settings.json"));
}

fn own(l: &str) -> bool {
    let last = l.rsplit('\\').next().unwrap_or("");
    crate::scan::suite_skip(l) && !l.starts_with(r"share\relay\") && !last.ends_with(".log")
        && !matches!(last, "live" | "gaming.flag" | "publishing.lock" | "shaders" | "perf.jsonl" | "busy.lock" | "partial")
}

/// The taskbar's "Cosmos Shell" switch says what is so on this laptop.
fn shell_switch(f: &Path) {
    let Some(mut v) = std::fs::read(f).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return };
    let on = sys::galaxy_shell_on();
    if v.get("galaxy_shell").and_then(|x| x.as_bool()).is_none_or(|x| x == on) { return; }
    v["galaxy_shell"] = on.into();
    if let Ok(b) = serde_json::to_vec_pretty(&v) { let _ = std::fs::write(f, b); }
}

/// Sign-ins entered on this laptop that the old one didn't have.
pub fn keep_sign_ins(old: &HashSet<String>) {
    let data = sys::data_root();
    let Some(parent) = data.parent() else { return };
    let mut asides: Vec<PathBuf> = sys::list(parent).unwrap_or_default().into_iter().filter(|e| e.is_dir() && e.name.to_string_lossy().starts_with("GalaxyStudio before the move ")).map(|e| parent.join(e.name)).collect();
    asides.sort();
    let Some(aside) = asides.last() else { return };
    for (p, dir) in walk(aside) {
        if dir { continue; }
        let rel = p.strip_prefix(aside).unwrap();
        let to = data.join(rel);
        if to.exists() || old.contains(&rel.to_string_lossy().to_lowercase()) || std::fs::metadata(&p).map_or(true, |m| !(21..65536).contains(&m.len())) { continue; }
        if std::fs::read(&p).is_ok_and(|b| sys::is_sealed(&b)) {
            if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(d); }
            let _ = std::fs::copy(&p, &to);
        }
    }
}

// ---------------------------------------------------------------- closing and opening the apps

/// Closes every Cosmos app here. First the way each one offers; an app with an open window is waited
/// for (it may ask about unsaved work), one without a window is ended. False = Cosmos Move is closing.
fn close_apps(sh: &Shared, closed: &mut Vec<Closed>) -> bool {
    let mut asked: Vec<(u32, Instant)> = vec![];
    let again = !closed.is_empty();
    loop {
        if sh.with(|s| s.quit) { return false; }
        let open = sys::galaxy_apps();
        if open.is_empty() { return true; }
        let fresh: Vec<(u32, PathBuf)> = open.iter().filter(|a| !asked.iter().any(|x| x.0 == a.0)).cloned().collect();
        for (pid, exe) in &fresh {
            asked.push((*pid, Instant::now()));
            if !closed.iter().any(|c| c.exe == *exe) { closed.push(Closed { exe: exe.clone(), window: sys::main_window(*pid) }); }
        }
        let mut told = HashSet::new();
        // the taskbar first: in Cosmos Shell it brings Explorer back, which takes a moment
        for (pid, exe) in fresh.iter().filter(|a| name(&a.1) == "galaxytaskbar").chain(fresh.iter().filter(|a| name(&a.1) != "galaxytaskbar")) {
            match quit_switch(&name(exe)) {
                Some(arg) => if told.insert(exe.clone()) { sys::run(exe, &[arg], Duration::from_secs(12)); },
                None => sys::ask_to_close(*pid),
            }
        }
        if fresh.iter().any(|a| name(&a.1) == "galaxyupdate") { sys::quit_update_checker(); }
        let mut waiting = vec![];
        for (pid, exe) in sys::galaxy_apps() {
            let Some(t) = asked.iter().find(|x| x.0 == pid).map(|x| x.1) else { continue };
            let n = name(&exe);
            let bar = matches!(n.as_str(), "galaxytaskbar" | "galaxydesktop");
            let patience = if n == "galaxytaskbar" { 25 } else if again { 2 } else { 6 };
            if t.elapsed() < Duration::from_secs(patience) { continue; }
            if !bar && sys::main_window(pid) { waiting.push(sys::shown_name(&exe)); continue; }
            // Cosmos Shell's guard has the lower number of the two and would start the other one again
            sys::end(pid);
        }
        waiting.sort(); waiting.dedup();
        sh.with(|s| { s.status = if waiting.is_empty() { "Closing the Cosmos apps for a moment…" } else { "Waiting for a Cosmos app to close…" }.into(); s.open_apps = waiting; });
        std::thread::sleep(Duration::from_millis(250));
        // the session never stays without a shell
        if sys::galaxy_apps().iter().all(|a| name(&a.1) != "galaxytaskbar") && closed.iter().any(|c| name(&c.exe) == "galaxytaskbar") { sys::ensure_shell(); }
    }
}

fn name(exe: &Path) -> String { exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase() }

fn quit_switch(n: &str) -> Option<&'static str> {
    match n { "galaxytaskbar" | "galaxydesktop" | "galaxywrite" | "galaxyai" => Some("--quit"), "galaxyshare" => Some("--quit-for-host"), _ => None }
}

/// Opens what was closed: as Windows starts it at sign-in, or its window if it had one.
pub fn reopen(closed: &[Closed]) {
    let run = sys::user_values(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let mut list: Vec<&Closed> = closed.iter().collect();
    list.sort_by_key(|c| name(&c.exe) != "galaxytaskbar");
    for c in list {
        if sys::galaxy_apps().iter().any(|a| a.1 == c.exe) || !c.exe.is_file() { continue; }
        let n = name(&c.exe);
        let entry = run.iter().filter(|v| sys::is_text(v.kind)).map(sys::reg_text).find(|t| crate::suite::run_target(t).is_some_and(|p| p.eq_ignore_ascii_case(&c.exe.to_string_lossy())));
        let args: Vec<String> = match entry {
            // (the switches after the program; none of the Cosmos apps' entries has spaces inside one)
            Some(t) => t.trim_start_matches('"').get(c.exe.as_os_str().len()..).unwrap_or("").trim_start_matches('"').split_whitespace().map(str::to_string).collect(),
            None if c.window || matches!(n.as_str(), "galaxytaskbar" | "galaxydesktop") => vec![],
            None => continue,
        };
        let _ = std::process::Command::new(&c.exe).args(args).current_dir(c.exe.parent().unwrap_or(Path::new("."))).spawn();
        std::thread::sleep(Duration::from_millis(400));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn this_laptops_own_things() {
        for s in [r"taskbar\undo.json", r"settings\undo.json", r"messenger\webview2", "updates", r"index\qnn"] { assert!(own(s), "{s}"); }
        for s in ["live", r"share\relay\queue.json", r"taskbar\taskbar.log", r"taskbar\settings.json", r"share\partial", r"photo\shaders"] { assert!(!own(s), "{s}"); }
    }
}
