//! Chats, projects and notes of the local AI: one JSON file each in %LOCALAPPDATA%\GalaxyStudio\Chat\local.
//!
//! Every record counts how often each PC has changed it. So two PCs can tell which version is newer, and notice when
//! both changed the same one while they were apart: then the later one stays, and a chat's other version is kept beside
//! it as a chat of its own. A deleted record leaves a small file behind, or the other PC would bring it back.
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const KINDS: [&str; 3] = ["chat", "project", "note"];
/// How often each PC has changed a record.
pub type Counts = BTreeMap<String, u64>;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Rec {
    pub kind: String,
    pub id: String,
    pub counts: Counts,
    /// When and where it was changed last (milliseconds since 1970).
    pub changed: u64,
    pub by: String,
    #[serde(default)]
    pub gone: bool,
    /// chat: title, project, turns, items, summary, private, outside. project: name, instructions. note: text, project.
    pub body: Value,
}

impl Rec {
    pub fn new(kind: &str, body: Value) -> Rec { Rec { kind: kind.into(), id: new_id(), counts: Counts::new(), changed: 0, by: String::new(), gone: false, body } }
    pub fn text(&self, key: &str) -> &str { self.body[key].as_str().unwrap_or("") }
    /// A record from another PC names a file here, so its names are checked first.
    pub fn valid(&self) -> bool { valid_name(&self.kind, &self.id) && self.body.is_object() && !self.counts.is_empty() && self.counts.len() <= 64 && self.counts.keys().all(|k| k.len() <= 64) }
}

fn valid_name(kind: &str, id: &str) -> bool { KINDS.contains(&kind) && id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) }

/// What a list needs, without the whole chat.
#[derive(Clone, Debug)]
pub struct Head { pub id: String, pub title: String, pub project: String, pub changed: u64, pub gone: bool, pub counts: Counts }

pub fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
pub fn random<const N: usize>() -> [u8; N] { let mut b = [0; N]; getrandom::fill(&mut b).expect("Windows gives random numbers"); b }
pub fn new_id() -> String { hex(&random::<16>()) }
pub fn now() -> u64 { SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

/// `a` knows everything that `b` knows.
pub fn covers(a: &Counts, b: &Counts) -> bool { b.iter().all(|(k, n)| a.get(k).is_some_and(|m| m >= n)) }
fn joined(a: &Counts, b: &Counts) -> Counts { let mut c = a.clone(); for (k, n) in b { let m = c.entry(k.clone()).or_default(); *m = (*m).max(*n); } c }

/// The version that stays, and the other version of a chat if both went on in their own way. Every PC comes to the
/// same result, whichever version it had.
pub fn merge(a: Rec, b: Rec) -> (Rec, Option<Rec>) {
    if covers(&a.counts, &b.counts) { return (a, None); }
    if covers(&b.counts, &a.counts) { return (b, None); }
    let counts = joined(&a.counts, &b.counts);
    // what somebody went on with isn't deleted
    let a_wins = if a.gone != b.gone { b.gone } else { (a.changed, &a.by, a.body.to_string()) > (b.changed, &b.by, b.body.to_string()) };
    let (mut win, lose) = if a_wins { (a, b) } else { (b, a) };
    win.counts = counts;
    let items = |r: &Rec| r.body["items"].as_array().cloned().unwrap_or_default();
    let more = win.kind == "chat" && !win.gone && !lose.gone && !items(&win).starts_with(&items(&lose));
    let copy = more.then(|| {
        let mut c = lose;
        c.id = hex(&Sha256::digest(format!("{} {}", c.id, json!(c.counts))))[..32].into();
        let title = format!("{} (other version)", c.text("title"));
        c.body["title"] = title.into();
        c
    });
    (win, copy)
}

pub struct Store { dir: PathBuf, me: String, heads: HashMap<PathBuf, (SystemTime, u64, Head)> }

/// While this exists, no other program or thread writes to the store.
struct Lock(#[allow(dead_code)] Option<std::fs::File>);

impl Store {
    pub fn open() -> Store { Store::at(crate::util::data_dir().join("local")) }
    pub fn at(dir: PathBuf) -> Store {
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("device.txt");
        // with the PC's name: a copy of this folder on another PC (Cosmos Move) must not count as the same one
        let pc = std::env::var("COMPUTERNAME").unwrap_or_default();
        let read = || { let s = std::fs::read_to_string(&file).ok()?; let (id, name) = s.trim().split_once(' ').unwrap_or((s.trim(), "")); (id.len() == 32 && name == pc).then(|| id.to_string()) };
        let mut s = Store { me: String::new(), dir, heads: HashMap::new() };
        s.me = read().unwrap_or_else(|| {
            let _l = s.lock();
            // another program may have been faster
            read().unwrap_or_else(|| { let id = new_id(); let _ = write(&file, format!("{id} {pc}").as_bytes()); id })
        });
        s
    }
    pub fn me(&self) -> &str { &self.me }
    pub fn dir(&self) -> &Path { &self.dir }

    fn lock(&self) -> Lock {
        let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(self.dir.join("lock")).ok();
        Lock(f.filter(|f| f.lock().is_ok()))
    }
    fn path(&self, kind: &str, id: &str) -> PathBuf { self.dir.join(format!("{kind}-{id}.json")) }

    pub fn get(&self, kind: &str, id: &str) -> Option<Rec> {
        if !valid_name(kind, id) { return None; }
        serde_json::from_slice(&std::fs::read(self.path(kind, id)).ok()?).ok()
    }
    /// Without the deleted ones.
    pub fn alive(&self, kind: &str, id: &str) -> Option<Rec> { self.get(kind, id).filter(|r| !r.gone) }

    fn save(&self, r: &Rec) -> std::io::Result<()> { write(&self.path(&r.kind, &r.id), &serde_json::to_vec(r)?) }

    /// Saves a change that was made here. If another PC changed it meanwhile, both are brought together, and `r` is
    /// what stayed.
    pub fn put(&self, r: &mut Rec) -> std::io::Result<()> {
        let _l = self.lock();
        let old = self.get(&r.kind, &r.id);
        let n = old.as_ref().and_then(|o| o.counts.get(&self.me)).copied().unwrap_or(0).max(r.counts.get(&self.me).copied().unwrap_or(0));
        let based = old.as_ref().is_none_or(|o| covers(&r.counts, &o.counts));
        r.counts.insert(self.me.clone(), n + 1);
        (r.changed, r.by) = (now(), self.me.clone());
        if !based && let Some(o) = old {
            let (win, copy) = merge(o, r.clone());
            if let Some(c) = copy { self.save(&c)?; }
            *r = win;
        }
        self.save(r)
    }

    /// Changes a record that nobody else is working on.
    pub fn change(&self, kind: &str, id: &str, f: impl FnOnce(&mut Rec)) -> std::io::Result<()> {
        let mut r = self.alive(kind, id).ok_or(std::io::ErrorKind::NotFound)?;
        f(&mut r);
        self.put(&mut r)
    }

    pub fn delete(&self, kind: &str, id: &str) -> std::io::Result<()> { self.change(kind, id, |r| { r.gone = true; r.body = json!({}); }) }

    /// Takes in a record of another PC. True: something is new here.
    pub fn accept(&self, r: Rec) -> std::io::Result<bool> {
        if !r.valid() { return Err(std::io::ErrorKind::InvalidData.into()); }
        let _l = self.lock();
        let Some(old) = self.get(&r.kind, &r.id) else { self.save(&r)?; return Ok(true) };
        let (win, copy) = merge(old.clone(), r);
        if let Some(c) = copy && self.get(&c.kind, &c.id).is_none() { self.save(&c)?; }
        if win == old { return Ok(false); }
        self.save(&win)?;
        Ok(true)
    }

    /// All records of a kind, the newest first. Files that didn't change since the last time are not read again.
    pub fn list(&mut self, kind: &str) -> Vec<Head> {
        let start = format!("{kind}-");
        let mut out = Vec::new();
        let mut there = std::collections::HashSet::new();
        for e in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_prefix(&start).and_then(|n| n.strip_suffix(".json")) else { continue };
            let Ok(m) = e.metadata() else { continue };
            let (path, time) = (e.path(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH));
            there.insert(path.clone());
            if let Some(h) = self.heads.get(&path).filter(|h| (h.0, h.1) == (time, m.len())) { out.push(h.2.clone()); continue; }
            let Some(r) = self.get(kind, id) else { continue };
            let title = r.text(match kind { "chat" => "title", "project" => "name", _ => "text" }).to_string();
            let h = Head { id: r.id.clone(), title, project: r.text("project").into(), changed: r.changed, gone: r.gone, counts: r.counts.clone() };
            self.heads.insert(path, (time, m.len(), h.clone()));
            out.push(h);
        }
        self.heads.retain(|p, _| there.contains(p) || !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(&start)));
        out.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.id.cmp(&b.id)));
        out
    }
    pub fn living(&mut self, kind: &str) -> Vec<Head> { let mut l = self.list(kind); l.retain(|h| !h.gone); l }

    /// Deletes a project with its notes. Its chats stay, without a project.
    pub fn delete_project(&mut self, id: &str) -> std::io::Result<()> {
        for n in self.living("note").iter().filter(|n| n.project == id) { self.delete("note", &n.id)?; }
        for c in self.living("chat").iter().filter(|c| c.project == id) { self.change("chat", &c.id, |r| r.body["project"] = "".into())?; }
        self.delete("project", id)
    }
}

/// Complete or not at all.
pub fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", hex(&random::<4>())));
    let done = std::fs::File::create(&tmp).and_then(|mut f| { std::io::Write::write_all(&mut f, data)?; f.sync_all() }).and_then(|_| {
        // the other window or a virus scanner may be reading the old one just now
        for _ in 0..20 { match std::fs::rename(&tmp, path) { Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => std::thread::sleep(std::time::Duration::from_millis(15)), r => return r } }
        std::fs::rename(&tmp, path)
    });
    if done.is_err() { let _ = std::fs::remove_file(&tmp); }
    done
}

// ---------- what stays on this PC ----------

/// Choices for this PC alone. A folder is connected here and nowhere else, so another PC can never open one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Here {
    /// Project or chat → its folders.
    pub folders: BTreeMap<String, Vec<PathBuf>>,
    pub memory: bool,
    pub keep_chats: bool,
}
impl Default for Here { fn default() -> Self { Here { folders: BTreeMap::new(), memory: true, keep_chats: true } } }
impl Here {
    fn file(s: &Store) -> PathBuf { s.dir.join("here.json") }
    pub fn load(s: &Store) -> Here { std::fs::read(Here::file(s)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    pub fn save(&self, s: &Store) { let _ = write(&Here::file(s), &serde_json::to_vec_pretty(self).unwrap_or_default()); }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn temp(name: &str) -> Store {
        let d = std::env::temp_dir().join(format!("cosmos-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Store::at(d)
    }
    pub fn chat(title: &str, said: &[&str]) -> Rec { Rec::new("chat", json!({ "title": title, "project": "", "items": said.iter().map(|s| json!({ "k": "user", "text": s })).collect::<Vec<_>>() })) }
    /// Everything one PC has, given to the other.
    pub fn give(from: &mut Store, to: &Store) { for k in KINDS { for h in from.list(k) { to.accept(from.get(k, &h.id).unwrap()).unwrap(); } } }
    pub fn state(s: &mut Store) -> Vec<String> { let mut v: Vec<String> = KINDS.iter().flat_map(|k| { let l = s.list(k); l.into_iter().map(|h| s.get(k, &h.id).unwrap()).collect::<Vec<_>>() }).map(|r| serde_json::to_string(&r).unwrap()).collect(); v.sort(); v }

    #[test]
    fn kept_and_deleted() {
        let mut s = temp("kept");
        let mut c = chat("a", &["hi"]);
        s.put(&mut c).unwrap();
        assert_eq!(s.living("chat")[0].title, "a");
        s.change("chat", &c.id, |r| r.body["title"] = "b".into()).unwrap();
        assert_eq!(s.living("chat")[0].title, "b");
        s.delete("chat", &c.id).unwrap();
        assert!(s.living("chat").is_empty() && s.list("chat").len() == 1 && s.alive("chat", &c.id).is_none());
        assert!(!std::fs::read_to_string(s.path("chat", &c.id)).unwrap().contains("hi"));
        assert!(s.get("chat", "..\\..\\x").is_none());
        let mut bad = c.clone();
        bad.id = "../../../../evil".into();
        assert!(s.accept(bad).is_err());
        std::fs::remove_dir_all(s.dir()).unwrap();
    }

    #[test]
    fn two_pcs_come_to_the_same() {
        let (mut a, mut b) = (temp("pc1"), temp("pc2"));
        let mut c = chat("trip", &["one"]);
        a.put(&mut c).unwrap();
        give(&mut a, &b);
        // goes on there, then here: a newer version, no copy
        b.change("chat", &c.id, |r| r.body["items"].as_array_mut().unwrap().push(json!({ "k": "ai", "text": "two" }))).unwrap();
        give(&mut b, &a);
        assert_eq!(a.get("chat", &c.id).unwrap().body["items"].as_array().unwrap().len(), 2);
        // both go on while apart
        for (s, t) in [(&a, "from a"), (&b, "from b")] { s.change("chat", &c.id, |r| r.body["items"].as_array_mut().unwrap().push(json!({ "k": "user", "text": t }))).unwrap(); std::thread::sleep(std::time::Duration::from_millis(5)); }
        give(&mut a, &b);
        give(&mut b, &a);
        give(&mut a, &b);
        assert_eq!(state(&mut a), state(&mut b));
        let l = a.living("chat");
        assert_eq!(l.len(), 2);
        assert_eq!(a.get("chat", &c.id).unwrap().body["items"][2]["text"], "from b");
        assert!(l.iter().any(|h| h.title == "trip (other version)"));
        // deleted here, gone on with there: it stays
        a.delete("chat", &c.id).unwrap();
        b.change("chat", &c.id, |r| r.body["title"] = "new".into()).unwrap();
        give(&mut a, &b);
        give(&mut b, &a);
        assert_eq!(state(&mut a), state(&mut b));
        assert_eq!(a.alive("chat", &c.id).unwrap().text("title"), "new");
        // deleted by one who knows everything: gone on both
        a.delete("chat", &c.id).unwrap();
        give(&mut a, &b);
        assert!(b.alive("chat", &c.id).is_none());
        for s in [a, b] { std::fs::remove_dir_all(s.dir()).unwrap(); }
    }

    /// The window has a chat open that another PC changes meanwhile.
    #[test]
    fn nothing_is_lost_while_open() {
        let (mut a, b) = (temp("open1"), temp("open2"));
        let mut c = chat("x", &["one"]);
        a.put(&mut c).unwrap();
        give(&mut a, &b);
        b.change("chat", &c.id, |r| r.body["items"].as_array_mut().unwrap().push(json!("there"))).unwrap();
        a.accept(b.get("chat", &c.id).unwrap()).unwrap();
        c.body["items"].as_array_mut().unwrap().push(json!("here"));
        a.put(&mut c).unwrap();
        assert_eq!(c.body["items"][1], "here");
        assert!(covers(&c.counts, &b.get("chat", &c.id).unwrap().counts));
        assert_eq!(a.living("chat").len(), 2);
        for s in [a, b] { std::fs::remove_dir_all(s.dir()).unwrap(); }
    }

    #[test]
    fn a_project_goes_with_its_notes() {
        let mut s = temp("project");
        let mut p = Rec::new("project", json!({ "name": "House", "instructions": "" }));
        s.put(&mut p).unwrap();
        let (mut n, mut m) = (Rec::new("note", json!({ "text": "roof", "project": p.id })), Rec::new("note", json!({ "text": "me", "project": "" })));
        let mut c = chat("c", &["q"]);
        c.body["project"] = p.id.clone().into();
        for r in [&mut n, &mut m, &mut c] { s.put(r).unwrap(); }
        s.delete_project(&p.id).unwrap();
        assert!(s.living("project").is_empty() && s.living("note").len() == 1 && s.living("chat")[0].project.is_empty());
        std::fs::remove_dir_all(s.dir()).unwrap();
    }
}
