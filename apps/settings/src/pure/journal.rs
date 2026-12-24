//! The undo journal's data and rules, without any Windows calls (undo.rs adds the file's place and
//! how each change is put back).
//!
//! Every change is recorded *before* it is applied, with the value it replaces. Repeated changes of
//! the same setting keep the first (original) value, so one Undo always goes back to how things were
//! before Cosmos Settings touched it. Admin changes keep the exact `--apply` pair that puts the old
//! value back; undoing them goes through UAC again.
//!
//! The file is read again before every edit (a second Cosmos Settings window may have written it),
//! entries this version can't read are kept as they are, and a damaged file is copied aside.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::undo_logic;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Hive { Hkcu, Hklm }

/// A registry value, or its absence (`None`), which undo restores by deleting the value.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Val {
    None, Dword(u32), Sz(String), Bin(Vec<u8>),
    /// REG_EXPAND_SZ (a text with %VARIABLES%).
    Expand(String),
    /// Any other type (REG_QWORD, REG_MULTI_SZ, …): its type number and bytes, so undo writes back exactly this.
    Raw(u32, Vec<u8>),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Change {
    /// A per-user registry value (HKCU).
    Reg { hive: Hive, key: String, name: String, prev: Val },
    /// Windows 11 power mode overlay (GUID text).
    Mode { prev: String },
    /// A visual-effects setting (see sys/visual.rs) and its previous value.
    Visual { id: String, prev: u32 },
    /// Display brightness in %.
    Brightness { prev: u8 },
    /// Wi-Fi / Bluetooth radio state.
    Radio { kind: String, prev_on: bool },
    /// A key of the shared %LOCALAPPDATA%\GalaxyStudio\suite.json (None = key was absent).
    Suite { key: String, prev: Option<Value> },
    /// Cosmos default-app registration written by us (undo removes it).
    DefaultApp { app: String },
    /// Store app removed for this user (undo re-registers it or opens its Store page).
    Appx { family: String },
    /// Admin action: the `--apply` id and the value that restores the previous state.
    Admin { action: String, prev: String },
    /// A key of another Cosmos app's settings file (sys/appcfg.rs); None = the key was absent.
    AppCfg { app: String, path: Vec<String>, prev: Option<Value> },
    /// A power plan value written as the user (admin only if Windows refuses). `scheme` = the plan it
    /// belongs to (GUID text; empty in journals before 0.4.4 = the active plan).
    Power { key: String, src: String, prev: u32, #[serde(default)] scheme: String },
    /// Master volume / microphone level in % and mute (Core Audio).
    Volume { input: bool, prev: u8 },
    Mute { input: bool, prev: bool },
    /// One app's volume in the mixer (by exe name), in %.
    AppVolume { app: String, prev: u8 },
    /// Display mode of one screen (`\\.\DISPLAY1`): width, height, refresh, orientation 0–3.
    DisplayMode { device: String, prev: [u32; 4] },
    /// Desktop wallpaper per monitor (IDesktopWallpaper monitor id, image path).
    Wallpaper { prev: Vec<(String, String)> },
    WallpaperPos { prev: i32 },
    /// A SystemParametersInfo input setting (sys/input.rs) and its previous value.
    Input { id: String, prev: i64 },
    /// The mouse pointers: every value of `Control Panel\Cursors` that a pointer set uses (sys/pointers.rs).
    Pointers { prev: Vec<(String, Val)> },
    /// Time zone key name ("W. Europe Standard Time").
    TimeZone { prev: String },
    /// A setting of the Galaxy Buds (pure/buds.rs) and its previous value.
    Buds { id: String, prev: u8 },
    /// Mobile hotspot on/off.
    Hotspot { prev_on: bool },
}

impl Change {
    pub fn admin(&self) -> bool { matches!(self, Change::Admin { .. }) }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// Setting key; rows look their Undo button up by it.
    pub key: String,
    /// "Power mode: Balanced → Best performance"
    pub label: String,
    pub page: String,
    /// Unix seconds.
    pub when: u64,
    pub changes: Vec<Change>,
    /// Being applied or put back right now (only means something in this process).
    #[serde(default)] pub pending: bool,
    /// Changes whenever the entry does, so work that finishes later can tell if it is still the same.
    #[serde(skip)] pub rev: u64,
}

impl Entry {
    pub fn admin(&self) -> bool { self.changes.iter().any(Change::admin) }
}

/// What `record` did, to take it back when the change wasn't made after all.
#[derive(Clone, Debug)]
pub struct Ticket { id: u64, rev: u64, before: Option<Entry> }

/// Held while the file is read, edited and written (other Cosmos Settings processes wait).
pub type Guard = Option<Box<dyn std::any::Any>>;

pub struct Journal {
    pub entries: Vec<Entry>,
    /// Entries of the file this version doesn't understand (a newer version's): written back untouched.
    kept: Vec<Value>,
    next_id: u64,
    path: PathBuf,
    lock: fn() -> Guard,
    rev: u64,
    /// The file was damaged: where its copy is (shown to the user once).
    pub damaged: Option<PathBuf>,
}

#[derive(Default)]
struct Disk { entries: Vec<Entry>, kept: Vec<Value>, next_id: u64 }

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }

/// The file's entries, one by one; `Err` when it isn't a journal at all.
fn parse(b: &[u8]) -> Result<Disk, String> {
    let v: Value = serde_json::from_slice(b).map_err(|e| e.to_string())?;
    let o = v.as_object().ok_or("not a JSON object")?;
    let list = match o.get("entries") { None => vec![], Some(e) => e.as_array().ok_or("no list of entries")?.clone() };
    let mut d = Disk { next_id: o.get("next_id").and_then(Value::as_u64).unwrap_or(0), ..Default::default() };
    for e in list {
        // never hand out an id that is in the file, whatever next_id says
        d.next_id = d.next_id.max(e.get("id").and_then(Value::as_u64).unwrap_or(0));
        match serde_json::from_value::<Entry>(e.clone()) {
            // still marked pending = the app closed while UAC was open. Undoing it is harmless either
            // way (it writes the value that was there before), so it counts as applied.
            Ok(mut x) => { x.pending = false; d.entries.push(x); }
            Err(_) => d.kept.push(e),
        }
    }
    Ok(d)
}

impl Journal {
    pub fn open(path: PathBuf, lock: fn() -> Guard) -> Self {
        let mut j = Journal { entries: vec![], kept: vec![], next_id: 0, path, lock, rev: 0, damaged: None };
        let _ = j.reload();
        j
    }

    /// Re-read from disk (another Cosmos Settings window may have changed it).
    pub fn reload(&mut self) -> Result<(), String> { let _g = (self.lock)(); self.sync() }

    fn new_rev(&mut self) -> u64 { self.rev += 1; self.rev }

    /// Take the file's state over; entries in work here keep their state. `Err` = the file is there but
    /// can't be read now: nothing may be written then, or everything in it would be lost.
    fn sync(&mut self) -> Result<(), String> {
        let mut disk = Disk::default();
        for attempt in 0..5u64 {
            if attempt > 0 { std::thread::sleep(Duration::from_millis(20 * attempt)); }
            match std::fs::read(&self.path) {
                Ok(b) if b.is_empty() => {}
                Ok(b) => match parse(&b) { Ok(d) => disk = d, Err(_) => self.set_aside(&b)? },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) if attempt == 4 => return Err(e.to_string()),
                Err(_) => continue,
            }
            break;
        }
        let mut old = std::mem::take(&mut self.entries);
        for mut e in disk.entries {
            match old.iter().position(|o| o.id == e.id && o.key == e.key).map(|i| old.remove(i)) {
                Some(o) if o.when == e.when && o.label == e.label && o.changes == e.changes => { e.rev = o.rev; e.pending = o.pending; }
                _ => e.rev = self.new_rev(),
            }
            self.entries.push(e);
        }
        self.entries.extend(old.into_iter().filter(|e| e.pending));
        self.kept = disk.kept;
        self.next_id = self.next_id.max(disk.next_id);
        Ok(())
    }

    /// Keep a copy of a damaged file before a new one takes its place.
    fn set_aside(&mut self, b: &[u8]) -> Result<(), String> {
        for n in 1..100 {
            let p = self.path.with_extension(format!("damaged{n}.json"));
            match std::fs::read(&p) {
                Ok(x) if x == b => return Ok(()),
                Ok(_) => continue,
                Err(_) => { std::fs::write(&p, b).map_err(|e| e.to_string())?; self.damaged = Some(p); return Ok(()); }
            }
        }
        Err("too many damaged copies".into())
    }

    /// Written atomically (temp file, flushed, renamed) so a crash never leaves a half-written journal.
    fn save(&self) -> Result<(), String> {
        use std::io::Write;
        let mut list: Vec<Value> = self.kept.clone();
        for e in &self.entries { list.push(serde_json::to_value(e).map_err(|e| e.to_string())?); }
        let b = serde_json::to_vec_pretty(&serde_json::json!({ "entries": list, "next_id": self.next_id })).map_err(|e| e.to_string())?;
        if let Some(d) = self.path.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let tmp = self.path.with_extension("json.tmp");
        let mut r = Ok(());
        for attempt in 0..5u64 {
            if attempt > 0 { std::thread::sleep(Duration::from_millis(20 * attempt)); }
            r = std::fs::File::create(&tmp).and_then(|mut f| { f.write_all(&b)?; f.sync_all() }).and_then(|_| std::fs::rename(&tmp, &self.path));
            if r.is_ok() { return Ok(()); }
        }
        let _ = std::fs::remove_file(&tmp);
        r.map_err(|e| e.to_string())
    }

    pub fn find(&self, key: &str) -> Option<&Entry> { self.entries.iter().find(|e| e.key == key && !e.pending) }

    /// The change "Undo last change" puts back.
    pub fn last(&self) -> Option<&Entry> {
        let v: Vec<(u64, u64, bool)> = self.entries.iter().map(|e| (e.id, e.when, e.pending)).collect();
        let id = undo_logic::last_entry(&v)?;
        self.entries.iter().find(|e| e.id == id)
    }

    /// Record a change before applying it. If the setting was already changed earlier, the original
    /// previous values are kept (only new parts are added) and the label is updated.
    /// Fails (and nothing must be applied) when the journal can't be read or written.
    pub fn record(&mut self, key: &str, page: &str, label: String, changes: Vec<Change>, pending: bool) -> Result<Ticket, String> {
        let _g = (self.lock)();
        self.sync()?;
        let rev = self.new_rev();
        let (id, before) = if let Some(e) = self.entries.iter_mut().find(|e| e.key == key) {
            let before = e.clone();
            // keep the original "before" of each target; add targets not seen yet
            undo_logic::merge_changes(&mut e.changes, changes, same_target);
            e.label = undo_logic::merge_label(&e.label, &label);
            e.when = now();
            e.pending = pending;
            e.rev = rev;
            (e.id, Some(before))
        } else {
            self.next_id += 1;
            self.entries.push(Entry { id: self.next_id, key: key.into(), label, page: page.into(), when: now(), changes, pending, rev });
            (self.next_id, None)
        };
        let t = Ticket { id, rev, before };
        if let Err(e) = self.save() { self.put_back(&t); return Err(e); }
        Ok(t)
    }

    fn put_back(&mut self, t: &Ticket) {
        let Some(i) = self.entries.iter().position(|e| e.id == t.id && e.rev == t.rev) else { return };
        match &t.before {
            Some(b) => { let rev = self.new_rev(); self.entries[i] = Entry { pending: false, rev, ..b.clone() }; }
            None => { self.entries.remove(i); }
        }
    }

    /// The change went through (or part of it did): it can be undone from now on.
    pub fn commit(&mut self, t: &Ticket) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.id == t.id && e.rev == t.rev) { e.pending = false; }
    }

    /// The changes weren't made (cancelled, refused): the journal goes back to what it said before.
    /// An earlier change of the same setting stays undoable.
    pub fn rollback(&mut self, list: &[Ticket]) {
        if list.is_empty() { return; }
        let _g = (self.lock)();
        let ok = self.sync().is_ok();
        for t in list.iter().rev() { self.put_back(t); }
        if ok { let _ = self.save(); }
    }

    /// Entries that are about to be put back (none that is already in work). Their Undo buttons go away
    /// until `undone` or `undo_failed`.
    pub fn begin_undo(&mut self, ids: &[u64]) -> Vec<Entry> {
        let mut out = vec![];
        for e in self.entries.iter_mut().filter(|e| ids.contains(&e.id) && !e.pending) { out.push(e.clone()); e.pending = true; }
        out
    }

    pub fn undo_failed(&mut self, list: &[Entry]) {
        for u in list { if let Some(e) = self.entries.iter_mut().find(|e| e.id == u.id && e.rev == u.rev) { e.pending = false; } }
    }

    /// These entries were put back: forget them, unless the setting was changed again meanwhile.
    pub fn undone(&mut self, list: &[Entry]) {
        if list.is_empty() { return; }
        let _g = (self.lock)();
        let ok = self.sync().is_ok();
        for u in list {
            let Some(i) = self.entries.iter().position(|e| e.id == u.id && e.rev == u.rev) else { continue };
            self.entries.remove(i);
            // a later entry for the same thing holds the value between the two changes: from now on it
            // goes back to the original as well
            for e in &mut self.entries[i..] {
                for c in &mut e.changes {
                    if let Some(o) = u.changes.iter().find(|o| same_target(o, c)) { *c = o.clone(); }
                }
            }
        }
        if ok { let _ = self.save(); }
    }
}

/// What an admin action changes: some ids cover several things, told apart by part of the value.
fn admin_target<'a>(action: &'a str, prev: &'a str) -> (&'a str, &'a str) {
    let part = if action.starts_with("startup.") { prev.rsplit_once('|').map(|p| p.0) }
        else if action == "defender.exclude" { prev.split_once('|').map(|p| p.1) }
        else if action.starts_with("power.") { prev.split_once('@').map(|p| p.1) }
        else { None };
    (action, part.unwrap_or(""))
}

/// Two changes touch the same thing (so the older "before" value wins).
fn same_target(a: &Change, b: &Change) -> bool {
    use Change::*;
    match (a, b) {
        (Reg { hive: h1, key: k1, name: n1, .. }, Reg { hive: h2, key: k2, name: n2, .. }) => h1 == h2 && k1.eq_ignore_ascii_case(k2) && n1.eq_ignore_ascii_case(n2),
        (Mode { .. }, Mode { .. }) | (Brightness { .. }, Brightness { .. }) => true,
        (Visual { id: a, .. }, Visual { id: b, .. }) => a == b,
        (Radio { kind: a, .. }, Radio { kind: b, .. }) => a == b,
        (Suite { key: a, .. }, Suite { key: b, .. }) => a == b,
        (DefaultApp { app: a }, DefaultApp { app: b }) => a == b,
        (Appx { family: a }, Appx { family: b }) => a == b,
        (Admin { action: a, prev: p }, Admin { action: b, prev: q }) => admin_target(a, p) == admin_target(b, q),
        (AppCfg { app: a, path: p, .. }, AppCfg { app: b, path: q, .. }) => undo_logic::same_cfg_target(a, p, b, q),
        (Power { key: a, src: s, scheme: x, .. }, Power { key: b, src: t, scheme: y, .. }) => a == b && s == t && x == y,
        (Volume { input: a, .. }, Volume { input: b, .. }) | (Mute { input: a, .. }, Mute { input: b, .. }) => a == b,
        (AppVolume { app: a, .. }, AppVolume { app: b, .. }) => a.eq_ignore_ascii_case(b),
        (DisplayMode { device: a, .. }, DisplayMode { device: b, .. }) => a.eq_ignore_ascii_case(b),
        (Wallpaper { .. }, Wallpaper { .. }) | (WallpaperPos { .. }, WallpaperPos { .. }) | (TimeZone { .. }, TimeZone { .. }) | (Pointers { .. }, Pointers { .. }) | (Hotspot { .. }, Hotspot { .. }) => true,
        (Input { id: a, .. }, Input { id: b, .. }) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> Guard { None }
    /// A journal in its own empty folder.
    fn fresh(name: &str) -> (Journal, PathBuf) {
        let d = std::env::temp_dir().join(format!("gs-journal-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("undo.json");
        (Journal::open(p.clone(), none), p)
    }
    fn reg(name: &str, prev: u32) -> Change { Change::Reg { hive: Hive::Hkcu, key: "K".into(), name: name.into(), prev: Val::Dword(prev) } }
    fn rec(j: &mut Journal, key: &str, c: Change) -> Ticket { j.record(key, "P", format!("{key}: a → b"), vec![c], true).unwrap() }

    #[test]
    fn cancelled_change_keeps_the_earlier_undo() {
        let (mut j, p) = fresh("cancel");
        let a = rec(&mut j, "x", reg("x", 1));
        j.commit(&a);
        let b = rec(&mut j, "x", reg("x", 2));
        j.rollback(&[b]);
        assert_eq!(j.find("x").unwrap().changes, vec![reg("x", 1)]);
        assert_eq!(Journal::open(p, none).entries.len(), 1);
        let c = rec(&mut j, "y", reg("y", 5));
        j.rollback(&[c]);
        assert!(j.entries.iter().all(|e| e.key != "y"));
    }

    #[test]
    fn unknown_entries_survive() {
        let (_, p) = fresh("unknown");
        std::fs::write(&p, br#"{"entries":[{"id":7,"key":"n","label":"l","page":"p","when":1,"changes":[{"FromTheFuture":{"a":1}}]},
            {"id":2,"key":"x","label":"l","page":"p","when":1,"changes":[{"Power":{"key":"lid","src":"ac","prev":1}}],"pending":true}],"next_id":1}"#).unwrap();
        let mut j = Journal::open(p.clone(), none);
        assert_eq!(j.entries.len(), 1);
        assert!(j.find("x").is_some());
        let t = rec(&mut j, "y", reg("y", 1));
        assert_eq!(t.id, 8);
        let v: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        assert_eq!(v["entries"][0]["changes"][0]["FromTheFuture"]["a"], 1);
        assert_eq!(v["entries"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn damaged_file_is_copied_aside() {
        let (_, p) = fresh("damaged");
        std::fs::write(&p, b"{\"entries\":[{\"id\":1,").unwrap();
        let mut j = Journal::open(p.clone(), none);
        let copy = j.damaged.clone().unwrap();
        rec(&mut j, "x", reg("x", 1));
        assert_eq!(std::fs::read(copy).unwrap(), b"{\"entries\":[{\"id\":1,");
        assert_eq!(Journal::open(p, none).entries.len(), 1);
    }

    #[test]
    fn unreadable_file_blocks_changes() {
        let (_, p) = fresh("unreadable");
        std::fs::create_dir(&p).unwrap(); // reading a folder fails like a locked file does
        let mut j = Journal::open(p, none);
        assert!(j.record("x", "P", "l".into(), vec![reg("x", 1)], false).is_err());
        assert!(j.entries.is_empty());
    }

    #[test]
    fn two_windows_keep_each_others_entries() {
        let (mut a, p) = fresh("two");
        let mut b = Journal::open(p.clone(), none);
        let ta = rec(&mut a, "x", reg("x", 1));
        let tb = rec(&mut b, "y", reg("y", 2));
        assert_ne!(ta.id, tb.id);
        a.commit(&ta);
        a.reload().unwrap();
        assert_eq!(a.entries.len(), 2);
        let u = a.begin_undo(&[ta.id]);
        a.undone(&u);
        b.reload().unwrap();
        assert_eq!(b.entries.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), ["y"]);
    }

    #[test]
    fn changed_again_while_undoing_stays_undoable() {
        let (mut j, _) = fresh("again");
        let t = rec(&mut j, "x", reg("x", 1));
        j.commit(&t);
        let u = j.begin_undo(&[t.id]);
        assert!(j.begin_undo(&[t.id]).is_empty());
        let t2 = rec(&mut j, "x", reg("x", 1));
        j.undone(&u);
        j.commit(&t2);
        assert_eq!(j.find("x").unwrap().changes, vec![reg("x", 1)]);
    }

    #[test]
    fn undoing_the_older_of_two_leads_the_newer_back_to_the_original() {
        let (mut j, p) = fresh("rebase");
        // "Snappy" turned x off (it was 1), then the switch turned it on again (it was 0)
        let a = rec(&mut j, "preset", reg("x", 1));
        let b = rec(&mut j, "switch", reg("x", 0));
        j.commit(&a);
        j.commit(&b);
        let u = j.begin_undo(&[a.id]);
        j.undone(&u);
        assert_eq!(j.find("switch").unwrap().changes, vec![reg("x", 1)]);
        assert_eq!(Journal::open(p, none).entries[0].changes, vec![reg("x", 1)]);
    }

    #[test]
    fn admin_targets() {
        let a = |action: &str, prev: &str| Change::Admin { action: action.into(), prev: prev.into() };
        assert!(same_target(&a("startup.Run", "Steam|-"), &a("startup.Run", "Steam|03")));
        assert!(!same_target(&a("startup.Run", "Steam|-"), &a("startup.Run", "Teams|-")));
        assert!(!same_target(&a("defender.exclude", "remove|a"), &a("defender.exclude", "remove|b")));
        assert!(!same_target(&a("power.lid.ac", "1@A"), &a("power.lid.ac", "1@B")));
        assert!(same_target(&a("tzauto", "on"), &a("tzauto", "off")));
    }

    #[test]
    fn values_keep_their_type() {
        for v in [Val::None, Val::Expand("%PATH%".into()), Val::Raw(11, vec![1; 8]), Val::Bin(vec![2])] {
            let t = serde_json::to_string(&v).unwrap();
            assert_eq!(serde_json::from_str::<Val>(&t).unwrap(), v);
        }
        // written by 0.4.3 and older
        assert_eq!(serde_json::from_str::<Val>(r#"{"Dword":3}"#).unwrap(), Val::Dword(3));
        assert_eq!(serde_json::from_str::<Val>(r#""None""#).unwrap(), Val::None);
    }
}
