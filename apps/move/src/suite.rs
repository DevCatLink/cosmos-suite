//! The parts of the Cosmos apps a plain copy can't move: values sealed for one Windows account,
//! saved sign-ins, registry entries, and paths and names that change with the laptop.

use std::path::Path;

use crate::model::*;
use crate::sys;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Software\RegisteredApplications";

/// On the old laptop. Never logged; it only ever leaves through the encrypted connection.
pub fn collect(sealed: &[String], suite_root: Option<&str>) -> Extras {
    let mut x = Extras::default();
    for rel in sealed {
        match std::fs::read(sys::data_root().join(rel)).ok().and_then(|b| sys::unseal(&b)) {
            Some(b) => x.sealed.push((rel.clone(), b)),
            None => x.notes.push(format!("Windows couldn't open the saved sign-in in {rel}; sign in again in that app.")),
        }
    }
    x.sign_ins = sys::sign_ins();
    x.registry = registry(suite_root);
    let list = sys::installed_programs();
    if !list.is_empty() {
        let t: String = list.iter().map(|(n, v)| format!("{n}  {v}\r\n")).collect();
        x.files.push(("Programs that were installed.txt".into(), format!("\u{feff}Programs on {}:\r\n\r\n{t}", sys::computer()).into_bytes()));
    }
    x.files.extend(crate::bookmarks::collect());
    x
}

fn registry(suite_root: Option<&str>) -> Vec<RegValue> {
    let mut out = vec![];
    // start with Windows: only entries that point into the suite's folder
    if let Some(root) = suite_root.map(str::to_lowercase) {
        out.extend(sys::user_values(RUN).into_iter().filter(|v| sys::is_text(v.kind) && sys::reg_text(v).to_lowercase().trim_start_matches('"').starts_with(&format!("{root}\\"))));
    }
    // "open with" registrations. The Cosmos Shell switch (Winlogon) and folder handlers stay behind on purpose:
    // the new laptop starts with Windows' own shell until the user switches it on there
    let mut trees = vec![r"Software\GalaxyStudio".to_string()];
    trees.extend(sys::user_subkeys(r"Software\Classes").into_iter().filter(|k| k.starts_with("GalaxyStudio.")).map(|k| format!(r"Software\Classes\{k}")));
    for t in trees { tree(&t, 0, &mut out); }
    out.extend(sys::user_values(APPROVED).into_iter().filter(|v| v.name.starts_with("Galaxy "))); // COSMOS-KEEP: registry names
    for ext in sys::user_subkeys(r"Software\Classes").into_iter().filter(|k| k.starts_with('.')) {
        out.extend(sys::user_values(&format!(r"Software\Classes\{ext}\OpenWithProgids")).into_iter().filter(|v| v.name.starts_with("GalaxyStudio.")));
    }
    out
}
fn tree(key: &str, depth: usize, out: &mut Vec<RegValue>) {
    if depth > 8 || out.len() > 20_000 { return; }
    out.extend(sys::user_values(key));
    for k in sys::user_subkeys(key) { tree(&format!("{key}\\{k}"), depth + 1, out); }
}

/// Only these places are ever written, whatever the other side sends.
fn allowed(v: &RegValue) -> bool {
    let k = v.key.to_lowercase();
    k == RUN.to_lowercase() || (k == APPROVED.to_lowercase() && v.name.starts_with("Galaxy ") /* COSMOS-KEEP: registry names */) || k == r"software\galaxystudio" || k.starts_with(r"software\galaxystudio\")
        || k.starts_with(r"software\classes\galaxystudio.") || (k.starts_with(r"software\classes\.") && k.ends_with(r"\openwithprogids") && v.name.starts_with("GalaxyStudio."))
}

/// Old folders → new ones, in the order they have to be tried.
#[derive(Clone, Default)]
pub struct Moves(pub Vec<(String, String)>);
impl Moves {
    pub fn text(&self, t: &str) -> String {
        let mut t = t.to_string();
        for (a, b) in &self.0 { t = replace_path(&t, a, b); }
        t
    }
    /// The same inside JSON (doubled backslashes) and in the forms with forward slashes.
    pub fn json(&self, t: &str) -> String {
        let mut t = t.to_string();
        for (a, b) in &self.0 {
            let d = |s: &str| s.replace('\\', "\\\\");
            t = replace_path(&t, &d(a), &d(b));
            t = replace_path(&t, &a.replace('\\', "/"), &b.replace('\\', "/"));
        }
        t
    }
    pub fn none(&self) -> bool { self.0.is_empty() }
}

/// Case-insensitive, and only where the folder name ends (C:\Users\An must not match C:\Users\Anna).
fn replace_path(t: &str, from: &str, to: &str) -> String {
    if from.is_empty() { return t.into(); }
    // ASCII lowercase keeps every byte position
    let (low, f) = (t.to_ascii_lowercase(), from.to_ascii_lowercase());
    let mut out = String::with_capacity(t.len());
    let mut at = 0;
    while let Some(i) = low[at..].find(&f).map(|i| i + at) {
        let end = i + f.len();
        let ends = t[end..].chars().next().is_none_or(|c| matches!(c, '\\' | '/' | '"' | '\'' | ';' | ',' | '\r' | '\n'));
        out.push_str(&t[at..i]);
        out.push_str(if ends { to } else { &t[i..end] });
        at = end;
    }
    out.push_str(&t[at..]);
    out
}

/// Fixes a settings file of the suite after copying. `None` = nothing to change.
pub fn adapt(rel: &str, b: &[u8], moves: &Moves, old_pc: &str, new_pc: &str) -> Option<Vec<u8>> {
    let l = rel.to_lowercase();
    if !(l.ends_with(".json") || l.ends_with(".jsonl")) { return None; }
    let t = std::str::from_utf8(b).ok()?;
    let mut n = if moves.none() { t.to_string() } else { moves.json(t) };
    // the name other devices see: this laptop's own, unless the user had chosen one
    if matches!(l.as_str(), r"share\settings.json" | r"display\settings.json")
        && let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&n)
        && let Some(d) = v.get_mut("device_name")
        && d.as_str().is_some_and(|s| s.eq_ignore_ascii_case(old_pc) || s.eq_ignore_ascii_case("Galaxy Book S") || s.eq_ignore_ascii_case("GalaxyBookS")) {
        *d = new_pc.into();
        n = serde_json::to_string_pretty(&v).ok()?;
    }
    (n != t).then(|| n.into_bytes())
}

/// On the new laptop, after the files. Returns lines for the report.
pub fn apply(x: &Extras, moves: &Moves, hold: &Path, keys: bool, suite: bool, problems: &mut Vec<String>) -> Vec<String> {
    let mut log = vec![];
    if keys {
        let mut n = 0;
        for (rel, b) in &x.sealed {
            let Some(p) = crate::new::below(&sys::data_root(), rel) else { continue };
            if p.exists() { log.push(format!("Kept the sign-in this laptop already had in {rel}.")); continue; }
            let ok = p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && sys::seal(b).is_some_and(|s| std::fs::write(&p, s).is_ok());
            if ok { n += 1 } else { problems.push(format!("Couldn't save the sign-in in {rel}; sign in again in that app.")); }
        }
        for s in &x.sign_ins { if sys::save_sign_in(s) { n += 1 } else { problems.push(format!("Windows didn't take the saved sign-in {}.", s.target)); } }
        if n > 0 { log.push(format!("Saved sign-ins and codes of the Cosmos apps moved and locked to this Windows account: {n}.")); }
    }
    if suite {
        let mut n = 0;
        for v in x.registry.iter().filter(|v| allowed(v)) {
            if sys::user_has(&v.key, &v.name) { continue; }
            let mut v = v.clone();
            if sys::is_text(v.kind) {
                v.data = sys::text_bytes(&moves.text(&sys::reg_text(&v)));
                // a start entry only for a program that really arrived
                if v.key.eq_ignore_ascii_case(RUN) && !run_target(&sys::reg_text(&v)).is_some_and(|p| Path::new(&p).is_file()) { problems.push(format!("\"{}\" won't start with Windows: its program isn't there.", v.name)); continue; }
            }
            if sys::user_set(&v) { n += 1; }
        }
        if n > 0 { sys::assoc_changed(); log.push("The Cosmos apps start with Windows and open their files as before. Cosmos Shell stays switched on or off as it is on this laptop.".into()); }
    }
    for (name, b) in &x.files {
        let Some(p) = crate::new::below(hold, name) else { continue };
        if p.parent().is_none_or(|d| std::fs::create_dir_all(d).is_err()) || std::fs::write(&p, b).is_err() { problems.push(format!("Couldn't write {}.", p.display())); }
    }
    log.extend(x.notes.iter().cloned());
    log
}
pub fn run_target(t: &str) -> Option<String> {
    if let Some(r) = t.strip_prefix('"') { return r.split('"').next().map(str::to_string); }
    let i = t.to_ascii_lowercase().find(".exe")?;
    Some(t[..i + 4].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn m() -> Moves { Moves(vec![(r"C:\Users\Lu".into(), r"C:\Users\new".into())]) }
    #[test]
    fn paths_change_only_where_they_end() {
        assert_eq!(m().text(r#""c:\users\lu\Downloads\x.exe" --tray"#), r#""C:\Users\new\Downloads\x.exe" --tray"#);
        assert_eq!(m().text(r"C:\Users\Lukas\x"), r"C:\Users\Lukas\x");
        assert_eq!(m().json(r#"{"a":"C:\\Users\\Lu\\Größe","b":"C:/Users/Lu/x","c":"C:\\Users\\Lu"}"#), r#"{"a":"C:\\Users\\new\\Größe","b":"C:/Users/new/x","c":"C:\\Users\\new"}"#);
    }
    #[test]
    fn device_name_follows_the_laptop() {
        let b = adapt(r"Share\settings.json", br#"{"device_name":"GALAXYBOOKS","x":1}"#, &Moves::default(), "GalaxyBookS", "BOOK4").unwrap();
        assert!(String::from_utf8(b).unwrap().contains("BOOK4"));
        assert!(adapt(r"Share\settings.json", br#"{"device_name":"My laptop"}"#, &Moves::default(), "GalaxyBookS", "BOOK4").is_none());
    }
    #[test]
    fn only_our_registry_places() {
        let v = |k: &str, n: &str| RegValue { key: k.into(), name: n.into(), kind: 1, data: vec![] };
        assert!(allowed(&v(r"Software\GalaxyStudio\Files", "x")) && allowed(&v(r"Software\Classes\.jpg\OpenWithProgids", "GalaxyStudio.Photo.jpg")));
        for k in [r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", r"Software\Classes\Directory\shell", r"Software\GalaxyStudioX"] { assert!(!allowed(&v(k, "Shell")), "{k}"); }
        assert_eq!(run_target(r#""C:\a b\x.exe" --tray"#).unwrap(), r"C:\a b\x.exe");
        assert_eq!(run_target(r"C:\a b\x.exe --tray").unwrap(), r"C:\a b\x.exe");
    }
}
