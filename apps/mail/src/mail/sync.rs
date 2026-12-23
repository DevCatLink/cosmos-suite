//! Background sync. Per account three threads, each with its own IMAP connection:
//! - **sync** (EcoQoS, low priority): folder list, header sync (CONDSTORE/QRESYNC when offered),
//!   the offline queue of changes, body prefetch for snippets. Wakes on commands or the interval.
//! - **fetch** (normal priority): bodies the user opens and server-side search, so a long sync never
//!   delays opening a message.
//! - **idle** (EcoQoS): IMAP IDLE on the inbox for push; one blocking read, no polling, so an idle
//!   account costs 0 % CPU.
//! One outbox thread sends queued messages with SMTP and retries with back-off when offline.
//! Metered networks (phone hotspot): headers only — bodies/attachments load when opened.

use std::collections::HashMap;
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use super::account::{self, Account, OAuthClients};
use super::imap::{self, Imap};
use super::store::{Db, FolderRow, NewMsg};
use super::{mime, util};

#[derive(Clone, Debug)]
pub struct SyncConfig {
    /// Minutes between full syncs (push covers the inbox in between).
    pub interval_min: u32,
    pub push: bool,
    /// Newest messages per folder on first sync.
    pub initial: u32,
    /// Bodies prefetched per inbox (snippets + instant opening); 0 = off.
    pub prefetch: u32,
    pub cache_mb: u32,
}

impl Default for SyncConfig {
    fn default() -> Self { SyncConfig { interval_min: 15, push: true, initial: 1000, prefetch: 40, cache_mb: 512 } }
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub text: String,
    pub error: bool,
    /// The server refused the credentials: stop retrying until the user signs in again.
    pub auth_failed: bool,
    pub syncing: bool,
    pub last_ok: i64,
    pub push: bool,
}

pub enum Event {
    /// The cache changed: reload the list and counts.
    Changed,
    Body(i64),
    BodyFailed(i64, String),
    /// New unread inbox messages (row ids) for notifications.
    NewMail(Vec<i64>),
    Search { token: u64, ids: Vec<i64>, error: Option<String> },
    /// Something the user should know once (toast).
    Notice(String),
    Sent { subject: String, warnings: Vec<String> },
    SendFailed { subject: String, error: String, permanent: bool },
}

#[derive(Debug)]
enum Cmd { SyncAll, SyncInbox, SyncFolder(i64), Ops, Older(i64), Body(i64), Search { folder: i64, query: String, token: u64 } }

pub struct Shared {
    pub cfg: RwLock<SyncConfig>,
    pub clients: RwLock<OAuthClients>,
    pub status: Mutex<HashMap<String, Status>>,
    pub metered: AtomicBool,
    pub saver: AtomicBool,
    events: Mutex<Sender<Event>>,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Sync-thread inboxes per account (the outbox thread asks them to run queued ops).
    senders: Mutex<HashMap<String, Sender<Cmd>>>,
    accounts: Mutex<Vec<Account>>,
    /// The outbox message on its way right now (0 = none): it can't be edited or deleted any more.
    sending: AtomicI64,
}

impl Shared {
    fn emit(&self, e: Event) {
        let _ = self.events.lock().unwrap().send(e);
        (self.wake)();
    }
    fn set_status(&self, acct: &str, f: impl FnOnce(&mut Status)) {
        f(self.status.lock().unwrap().entry(acct.to_string()).or_default());
        (self.wake)();
    }
    pub fn metered(&self) -> bool { self.metered.load(Ordering::Relaxed) }
    /// False once the account was removed: a sync still running must not write anything any more.
    fn has_account(&self, id: &str) -> bool { self.accounts.lock().unwrap().iter().any(|a| a.id == id) }
    fn kick_ops(&self, acct: &str) { if let Some(t) = self.senders.lock().unwrap().get(acct) { let _ = t.send(Cmd::Ops); } }
}

struct Worker {
    acct: Account,
    sync: Sender<Cmd>,
    fetch: Sender<Cmd>,
    idle_stop: Arc<AtomicBool>,
    idle_sock: Arc<Mutex<Option<TcpStream>>>,
    idle_thread: Option<std::thread::Thread>,
}

impl Worker {
    fn stop(&mut self) {
        self.idle_stop.store(true, Ordering::Relaxed);
        if let Some(s) = self.idle_sock.lock().unwrap().take() { let _ = s.shutdown(std::net::Shutdown::Both); }
        if let Some(t) = &self.idle_thread { t.unpark(); }
    }
}

pub struct Engine {
    pub shared: Arc<Shared>,
    pub events: Receiver<Event>,
    workers: HashMap<String, Worker>,
    outbox: Sender<()>,
}

impl Engine {
    pub fn new(cfg: SyncConfig, clients: OAuthClients, wake: impl Fn() + Send + Sync + 'static) -> Engine {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared { cfg: RwLock::new(cfg), clients: RwLock::new(clients), status: Mutex::new(HashMap::new()),
            metered: AtomicBool::new(false), saver: AtomicBool::new(false), events: Mutex::new(tx), wake: Box::new(wake),
            senders: Mutex::new(HashMap::new()), accounts: Mutex::new(Vec::new()), sending: AtomicI64::new(0) });
        let (otx, orx) = channel();
        let sh = shared.clone();
        let _ = std::thread::Builder::new().name("outbox".into()).spawn(move || outbox_thread(sh, orx));
        Engine { shared, events: rx, workers: HashMap::new(), outbox: otx }
    }

    /// Start/stop/restart account workers to match the configured accounts.
    pub fn set_accounts(&mut self, accounts: &[Account]) {
        let conn_key = |a: &Account| format!("{}|{}|{:?}|{}|{:?}|{}", a.imap_host, a.imap_port, a.imap_sec, a.imap_user, a.auth, a.enabled);
        let wanted: HashMap<&str, &Account> = accounts.iter().filter(|a| a.enabled).map(|a| (a.id.as_str(), a)).collect();
        let ids: Vec<String> = self.workers.keys().cloned().collect();
        for id in ids {
            let keep = wanted.get(id.as_str()).is_some_and(|a| conn_key(a) == conn_key(&self.workers[&id].acct));
            if !keep { if let Some(mut w) = self.workers.remove(&id) { w.stop(); } }
        }
        // the workers and the outbox thread read the accounts from here
        *self.shared.accounts.lock().unwrap() = accounts.to_vec();
        for (id, a) in wanted {
            match self.workers.get_mut(id) {
                Some(w) => w.acct = a.clone(),
                None => { let w = self.start(a.clone()); self.workers.insert(id.to_string(), w); }
            }
        }
        *self.shared.senders.lock().unwrap() = self.workers.iter().map(|(k, w)| (k.clone(), w.sync.clone())).collect();
    }

    fn start(&self, a: Account) -> Worker {
        self.shared.set_status(&a.id, |s| { *s = Status { text: "Connecting…".into(), ..Default::default() }; });
        let (stx, srx) = channel();
        let (ftx, frx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let sock = Arc::new(Mutex::new(None));
        let (sh, a1) = (self.shared.clone(), a.clone());
        let _ = std::thread::Builder::new().name(format!("sync {}", a.email)).spawn(move || sync_thread(sh, a1, srx));
        let (sh, a2) = (self.shared.clone(), a.clone());
        let _ = std::thread::Builder::new().name(format!("fetch {}", a.email)).spawn(move || fetch_thread(sh, a2, frx));
        let idle_thread = if self.shared.cfg.read().unwrap().push {
            let (sh, a3, stx3, stop2, sock2) = (self.shared.clone(), a.clone(), stx.clone(), stop.clone(), sock.clone());
            std::thread::Builder::new().name(format!("idle {}", a.email)).spawn(move || idle_thread(sh, a3, stx3, stop2, sock2)).ok().map(|h| h.thread().clone())
        } else { None };
        let _ = stx.send(Cmd::SyncAll);
        Worker { acct: a, sync: stx, fetch: ftx, idle_stop: stop, idle_sock: sock, idle_thread }
    }

    /// Restart everything (after push was switched on/off, or a sign-in was renewed).
    pub fn restart(&mut self, accounts: &[Account]) {
        for (_, mut w) in self.workers.drain() { w.stop(); }
        self.set_accounts(accounts);
    }

    pub fn sync_all(&self) { for w in self.workers.values() { let _ = w.sync.send(Cmd::SyncAll); } let _ = self.outbox.send(()); }
    pub fn sync_folder(&self, f: &FolderRow) { if let Some(w) = self.workers.get(&f.account) { let _ = w.sync.send(Cmd::SyncFolder(f.id)); } }
    pub fn load_older(&self, f: &FolderRow) { if let Some(w) = self.workers.get(&f.account) { let _ = w.sync.send(Cmd::Older(f.id)); } }
    pub fn ops_changed(&self, account: &str) { if let Some(w) = self.workers.get(account) { let _ = w.sync.send(Cmd::Ops); } }
    pub fn fetch_body(&self, account: &str, id: i64) { if let Some(w) = self.workers.get(account) { let _ = w.fetch.send(Cmd::Body(id)); } }
    /// False = nobody will answer (the account is paused).
    pub fn search(&self, f: &FolderRow, query: &str, token: u64) -> bool {
        self.workers.get(&f.account).is_some_and(|w| w.fetch.send(Cmd::Search { folder: f.id, query: query.to_string(), token }).is_ok())
    }
    pub fn kick_outbox(&self) { let _ = self.outbox.send(()); }
    pub fn is_sending(&self, outbox_id: i64) -> bool { self.shared.sending.load(Ordering::SeqCst) == outbox_id }

    /// Network came back or changed: reconnect push right away and catch up.
    pub fn network_changed(&self) {
        for w in self.workers.values() {
            // the old push connection may be dead without anyone noticing (standby, other Wi-Fi)
            if let Some(s) = w.idle_sock.lock().unwrap().take() { let _ = s.shutdown(std::net::Shutdown::Both); }
            if let Some(t) = &w.idle_thread { t.unpark(); }
        }
        self.sync_all();
    }
}

fn ecoqos() { crate::power::background_thread(); }

/// Header items fetched for the list.
fn header_items(c: &Imap) -> String {
    let gm = if c.has("X-GM-EXT-1") { " X-GM-THRID" } else { "" };
    format!("(UID FLAGS INTERNALDATE RFC822.SIZE{gm} BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE)])")
}

fn to_new(f: &imap::Fetched) -> Option<NewMsg> {
    let uid = f.uid()?;
    let hdr = f.section().unwrap_or(b"");
    let size = f.get("RFC822.SIZE").and_then(|v| v.num()).unwrap_or(0) as u32;
    let idate = f.get("INTERNALDATE").and_then(|v| v.text()).and_then(|s| util::parse_internaldate(&s)).unwrap_or(0);
    let thrid = f.get("X-GM-THRID").and_then(|v| v.num());
    Some(mime::summarize(uid, hdr, f.flags(), size, idate, thrid))
}

type Res<T> = Result<T, imap::Error>;

struct Sel { path: String, rw: bool, uidvalidity: u32 }

/// Connection holder that remembers the selected folder.
#[derive(Default)]
struct Conn {
    c: Option<Imap>,
    selected: Option<Sel>,
    /// Opened by an earlier job: after standby it may be dead, so one failure on it says little.
    reused: bool,
}

impl Conn {
    fn get(&mut self, sh: &Shared, a: &Account) -> Res<&mut Imap> {
        if self.c.is_none() {
            let clients = sh.clients.read().unwrap().clone();
            match account::open_imap(a, &clients) {
                Ok(c) => { self.c = Some(c); self.selected = None; self.reused = false; }
                Err((e, auth)) => {
                    sh.set_status(&a.id, |s| { s.text = e.clone(); s.error = true; s.auth_failed = auth; s.syncing = false; });
                    return Err(imap::Error::Proto(e));
                }
            }
        }
        Ok(self.c.as_mut().unwrap())
    }

    fn select(&mut self, sh: &Shared, a: &Account, path: &str, rw: bool) -> Res<&mut Imap> {
        self.get(sh, a)?;
        if !self.selected.as_ref().is_some_and(|s| s.path == path && (s.rw || !rw)) { self.open(sh, a, path, rw, None)?; }
        Ok(self.c.as_mut().unwrap())
    }

    /// SELECT even if the folder is open already (the answer tells what is new).
    fn open(&mut self, sh: &Shared, a: &Account, path: &str, rw: bool, known: Option<(u32, u64)>) -> Res<imap::Selected> {
        // a refused SELECT leaves no folder open
        self.get(sh, a)?;
        self.selected = None;
        let s = self.c.as_mut().unwrap().select(path, !rw, known)?;
        self.selected = Some(Sel { path: path.to_string(), rw, uidvalidity: s.uidvalidity });
        Ok(s)
    }

    fn drop_conn(&mut self) { *self = Conn::default(); }
}

// ---------------------------------------------------------------- sync thread

fn sync_thread(sh: Arc<Shared>, a: Account, rx: Receiver<Cmd>) {
    ecoqos();
    let Ok(mut db) = Db::open() else { return };
    let mut conn = Conn::default();
    let mut last_list: Option<Instant> = None;
    let mut failures = 0u32;
    loop {
        let (interval, saver) = (sh.cfg.read().unwrap().interval_min.max(1) as u64, sh.saver.load(Ordering::Relaxed));
        // battery saver: full syncs 3× less often (push on the inbox continues)
        let mut wait = interval * 60 * if saver { 3 } else { 1 };
        // after a failure: again in 1, 2, 4, … minutes instead of only at the next full sync
        if failures > 0 { wait = wait.min(60 << (failures - 1).min(6)); }
        let mut timer = false;
        let first = match rx.recv_timeout(Duration::from_secs(wait)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => { timer = true; Cmd::SyncAll }
            Err(RecvTimeoutError::Disconnected) => { if let Some(c) = &mut conn.c { c.logout(); } return; }
        };
        // coalesce a burst of commands (IDLE wake-ups, several UI actions)
        let mut cmds = vec![first];
        while let Ok(c) = rx.try_recv() { cmds.push(c); }
        let all = cmds.iter().any(|c| matches!(c, Cmd::SyncAll));
        // rejected credentials: don't hammer the server (accounts can get locked); wait for the user
        if sh.status.lock().unwrap().get(&a.id).is_some_and(|s| s.auth_failed) && (timer || !all) { continue; }
        sh.set_status(&a.id, |s| s.syncing = true);
        let mut folders: Vec<i64> = Vec::new();
        let mut olders = Vec::new();
        let mut inbox = false;
        for c in &cmds {
            match c {
                Cmd::SyncFolder(f) => if !folders.contains(f) { folders.push(*f) },
                Cmd::SyncInbox => inbox = true,
                Cmd::Older(f) => olders.push(*f),
                _ => {}
            }
        }
        let mut job = |conn: &mut Conn| -> Res<()> {
            run_ops(&sh, &a, &mut db, conn)?;
            if all || last_list.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)) || db.folder_by_role(&a.id, "inbox").is_none() {
                refresh_folders(&sh, &a, &mut db, conn)?;
                last_list = Some(Instant::now());
            }
            if all {
                for f in sync_set(&db, &a) {
                    match sync_folder(&sh, &a, &mut db, conn, &f) {
                        // one folder the server won't open must not keep the others from syncing
                        Err(e @ imap::Error::No(..)) if f.role != "inbox" => crate::log::write(&format!("sync {}: skipped {}: {e}", a.email, f.path)),
                        r => r?,
                    }
                }
            } else {
                if inbox { if let Some(f) = db.folder_by_role(&a.id, "inbox") { sync_folder(&sh, &a, &mut db, conn, &f)?; } }
                for &id in &folders { if let Some(f) = db.folder(id) { sync_folder(&sh, &a, &mut db, conn, &f)?; } }
            }
            for &id in &olders { if let Some(f) = db.folder(id) { load_older(&sh, &a, &mut db, conn, &f)?; } }
            run_ops(&sh, &a, &mut db, conn)?;
            if all && !sh.metered() && !crate::power::throttle() { prefetch(&sh, &a, &mut db, conn)?; }
            if all { db.trim_bodies(sh.cfg.read().unwrap().cache_mb as i64 * 1_048_576); }
            Ok(())
        };
        let reused = conn.c.is_some();
        conn.reused = reused;
        let mut r = job(&mut conn);
        if reused && r.as_ref().is_err_and(|e| !matches!(e, imap::Error::No(..))) {
            // the connection didn't survive standby or a network change: once more with a new one
            conn.drop_conn();
            r = job(&mut conn);
        }
        failures = if r.is_ok() { 0 } else { failures + 1 };
        match r {
            Ok(()) => sh.set_status(&a.id, |s| { s.syncing = false; s.error = false; s.auth_failed = false; s.last_ok = util::now(); s.text = String::new(); }),
            Err(e) => {
                conn.drop_conn();
                crate::log::write(&format!("sync {}: {e}", a.email));
                sh.set_status(&a.id, |s| { s.syncing = false; s.error = true; if s.text.is_empty() || !s.auth_failed { s.text = e.to_string(); } });
            }
        }
    }
}

/// Folders synced on "sync all": the special ones plus any folder the user has opened.
fn sync_set(db: &Db, a: &Account) -> Vec<FolderRow> {
    let mut v: Vec<FolderRow> = db.folders().into_iter().filter(|f| f.account == a.id && !f.noselect)
        .filter(|f| matches!(f.role.as_str(), "inbox" | "sent" | "drafts" | "archive" | "junk" | "trash") && !(a.is_gmail() && f.role == "archive") || f.synced_at > 1)
        .collect();
    v.sort_by_key(|f| f.role != "inbox"); // inbox first
    v
}

fn refresh_folders(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn) -> Res<()> {
    let list = conn.get(sh, a)?.list()?;
    let rows: Vec<(String, String, String, bool)> = list.iter().map(|f| {
        let nosel = f.attrs.iter().any(|x| x.eq_ignore_ascii_case("\\Noselect") || x.eq_ignore_ascii_case("\\NonExistent"));
        (f.name.clone(), f.delim.clone(), imap::role_of(f).to_string(), nosel)
    }).collect();
    if !rows.is_empty() && sh.has_account(&a.id) { db.set_folders(&a.id, &rows); }
    sh.emit(Event::Changed);
    Ok(())
}

fn sync_folder(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn, f: &FolderRow) -> Res<()> {
    let mut f = f.clone();
    let known = (f.uidvalidity != 0).then_some((f.uidvalidity, f.modseq));
    let sel = conn.open(sh, a, &f.path, true, known).map_err(|e| match e { imap::Error::No(c, t) => imap::Error::No(c, format!("{}: {t}", f.path)), e => e })?;
    let c = conn.c.as_mut().unwrap();
    let mut changed = false;
    if f.uidvalidity != 0 && sel.uidvalidity != f.uidvalidity {
        db.reset_folder(f.id);
        f.uidvalidity = 0;
        f.modseq = 0;
        changed = true;
    }
    let items = header_items(c);
    let cached_max = db.max_uid(f.id);
    let first = cached_max == 0;
    let mut new_ids = Vec::new();
    if sel.exists > 0 {
        if first {
            // newest N by sequence number, newest batch first so the list fills from the top
            let initial = sh.cfg.read().unwrap().initial.max(50);
            let lo = sel.exists.saturating_sub(initial) + 1;
            let mut hi = sel.exists;
            while hi >= lo {
                let start = hi.saturating_sub(199).max(lo);
                let got = c.fetch(&format!("{start}:{hi}"), &items)?;
                let rows: Vec<NewMsg> = got.iter().filter_map(to_new).collect();
                bump_contacts(db, &f, &rows);
                let ins = db.insert(f.id, &a.id, rows);
                // an inbox that was empty until now: what came since the last sync is new
                if f.uidvalidity != 0 && f.uidnext != 0 { new_ids.extend(ins.into_iter().filter(|x| x.1 >= f.uidnext)); }
                sh.emit(Event::Changed);
                if start == 1 || start == lo { break; }
                hi = start - 1;
            }
            changed = true;
        } else if sel.uidnext == 0 || sel.uidnext > cached_max + 1 {
            let got = c.uid_fetch(&format!("{}:*", cached_max + 1), &items)?;
            let rows: Vec<NewMsg> = got.iter().filter_map(to_new).filter(|m| m.uid > cached_max).collect();
            bump_contacts(db, &f, &rows);
            new_ids = db.insert(f.id, &a.id, rows);
            changed |= !new_ids.is_empty();
        }
    }
    // flag changes and deletions on the server
    if !first {
        if c.condstore() && f.modseq > 0 {
            if sel.highestmodseq != f.modseq {
                let flags: Vec<(u32, Vec<String>)> = if c.qresync() {
                    sel.changed.iter().map(|(u, fl, _)| (*u, fl.clone())).collect()
                } else {
                    c.uid_fetch(&format!("{}:*", db.min_uid(f.id).max(1)), &format!("(UID FLAGS) (CHANGEDSINCE {})", f.modseq))?
                        .iter().filter_map(|x| Some((x.uid()?, x.flags()))).collect()
                };
                changed |= db.update_flags(f.id, &flags) > 0;
            }
        } else if sel.exists > 0 {
            let lo = db.min_uid(f.id).max(1);
            let flags: Vec<(u32, Vec<String>)> = c.uid_fetch(&format!("{lo}:*"), "(UID FLAGS)")?
                .iter().filter_map(|x| Some((x.uid()?, x.flags()))).collect();
            changed |= db.update_flags(f.id, &flags) > 0;
        }
        if c.qresync() && f.modseq > 0 {
            changed |= db.delete_uids(f.id, &sel.vanished) > 0;
        } else {
            // cheap check first: if the counts add up, nothing was expunged in our window
            let local = db.uids(f.id);
            let lo = local.first().copied().unwrap_or(1);
            let server = if sel.exists > 0 { c.uid_search(&format!("UID {lo}:*"))? } else { Vec::new() };
            let set: std::collections::HashSet<u32> = server.into_iter().collect();
            let gone: Vec<u32> = local.into_iter().filter(|u| !set.contains(u)).collect();
            changed |= db.delete_uids(f.id, &gone) > 0;
        }
    }
    db.set_folder_state(f.id, sel.uidvalidity, sel.uidnext, sel.highestmodseq);
    if changed { sh.emit(Event::Changed); }
    // notifications: new unread mail in the inbox (not on the first sync of an account)
    if f.role == "inbox" && !new_ids.is_empty() {
        let fresh: Vec<i64> = new_ids.iter().filter_map(|(id, _)| db.msg(*id)).filter(|m| !m.seen && m.date > util::now() - 2 * 86_400).map(|m| m.id).collect();
        if !fresh.is_empty() { sh.emit(Event::NewMail(fresh)); }
    }
    Ok(())
}

fn bump_contacts(db: &Db, f: &FolderRow, rows: &[NewMsg]) {
    // people you write to rank above people who write to you
    if f.role == "sent" {
        for m in rows { for (n, a) in mime::parse_addresses(&format!("{}, {}", m.to, m.cc)) { db.bump_contact(&a, &n, 3); } }
    } else if f.role == "inbox" {
        for m in rows { db.bump_contact(&m.from_addr, &m.from_name, 1); }
    }
}

/// "Load older messages": the newest 500 on the server that aren't here yet (a server search may have
/// brought in much older ones, so "below the oldest we have" would leave a gap).
fn load_older(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn, f: &FolderRow) -> Res<()> {
    let have: std::collections::HashSet<u32> = db.uids(f.id).into_iter().collect();
    let Some(&max) = have.iter().max() else { return Ok(()) };
    let c = conn.select(sh, a, &f.path, false)?;
    let mut uids = c.uid_search(&format!("UID 1:{max}"))?;
    uids.retain(|u| *u < max && !have.contains(u));
    uids.sort_unstable();
    let take: Vec<u32> = uids.iter().rev().take(500).copied().collect();
    if take.is_empty() { return Ok(()); }
    let items = header_items(c);
    let got = c.uid_fetch(&imap::to_set(&take), &items)?;
    db.insert(f.id, &a.id, got.iter().filter_map(to_new).collect());
    sh.emit(Event::Changed);
    Ok(())
}

/// Download the newest bodies of the inbox in the background (never on metered networks).
fn prefetch(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn) -> Res<()> {
    let n = sh.cfg.read().unwrap().prefetch as usize;
    if n == 0 { return Ok(()); }
    let Some(inbox) = db.folder_by_role(&a.id, "inbox") else { return Ok(()) };
    let todo = db.missing_bodies(inbox.id, n, 2_000_000);
    if todo.is_empty() { return Ok(()); }
    let c = conn.select(sh, a, &inbox.path, false)?;
    for chunk in todo.chunks(10) {
        if crate::power::throttle() || sh.metered() { break; }
        let set = imap::to_set(&chunk.iter().map(|x| x.1).collect::<Vec<_>>());
        let got = c.uid_fetch(&set, "(UID BODY.PEEK[])")?;
        for g in got {
            let (Some(uid), Some(raw)) = (g.uid(), g.section()) else { continue };
            if let Some(&(id, _)) = chunk.iter().find(|x| x.1 == uid) { store_raw(db, id, raw); }
        }
        sh.emit(Event::Changed);
    }
    Ok(())
}

/// Parse and cache a downloaded message (snippet, search text, attachment flag).
pub fn store_raw(db: &Db, id: i64, raw: &[u8]) {
    let b = mime::parse_body(raw);
    let text = mime::plain_text(&b);
    let attach = b.attachments.iter().any(|x| !x.inline);
    db.store_body(id, raw, &mime::snippet(&text), &text.chars().take(20_000).collect::<String>(), attach);
}

// ---------------------------------------------------------------- offline queue

/// Queue kinds (data JSON):
/// - `flags`  {folder, uids, add, remove}
/// - `move`   {folder, uids, dest}          (archive, spam, move, delete-to-trash)
/// - `expunge` {folder, uids}               (delete forever, from Trash)
/// - `append` {folder, flags} + raw         (sent copy, draft)
fn run_ops(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn) -> Res<()> {
    for op in db.ops(&a.id) {
        let s = |k: &str| op.data.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let uids: Vec<u32> = op.data.get("uids").and_then(|v| v.as_array()).map(|v| v.iter().filter_map(|u| u.as_u64()).map(|u| u as u32).collect()).unwrap_or_default();
        let folder = s("folder");
        // (a very long list could go over the server's limit for one command)
        let sets: Vec<String> = uids.chunks(500).map(imap::to_set).collect();
        let row = db.folder_by_path(&a.id, &folder);
        let r: Res<()> = (|| {
            if op.kind != "append" {
                conn.select(sh, a, &folder, true)?;
                // the server renumbered the folder: these UIDs may be other messages now
                let now = conn.selected.as_ref().map_or(0, |s| s.uidvalidity);
                if row.as_ref().is_some_and(|f| f.uidvalidity != 0 && now != 0 && f.uidvalidity != now) {
                    return Err(imap::Error::No(None, "the folder was rebuilt on the server".into()));
                }
            }
            let c = conn.get(sh, a)?;
            match op.kind.as_str() {
                "flags" => {
                    for set in &sets {
                        if !s("add").is_empty() { c.uid_store(set, "+FLAGS", &s("add"))?; }
                        if !s("remove").is_empty() { c.uid_store(set, "-FLAGS", &s("remove"))?; }
                    }
                }
                "move" => {
                    let dest = s("dest");
                    for set in &sets {
                        match c.uid_move(set, &dest) {
                            Err(imap::Error::No(Some(code), _)) if code.starts_with("TRYCREATE") => { c.create(&dest)?; c.uid_move(set, &dest)?; }
                            r => r?,
                        }
                    }
                    if let Some(f) = &row { db.delete_uids(f.id, &uids); }
                }
                "expunge" => {
                    for set in &sets { c.uid_store(set, "+FLAGS", "\\Deleted")?; c.expunge(set)?; }
                    if let Some(f) = &row { db.delete_uids(f.id, &uids); }
                }
                "append" => {
                    let raw = op.raw.clone().unwrap_or_default();
                    match c.append(&folder, &s("flags"), &raw) {
                        Err(imap::Error::No(Some(code), _)) if code.starts_with("TRYCREATE") => { c.create(&folder)?; c.append(&folder, &s("flags"), &raw)?; }
                        r => { r?; }
                    }
                }
                _ => {}
            }
            Ok(())
        })();
        match r {
            Ok(()) => db.op_done(op.id),
            Err(e @ imap::Error::No(..)) if op.kind == "append" || e.is_temporary() => {
                // busy, or no room for a draft or a sent copy: keep it (it may be the only one) and try again later
                db.op_retry(op.id, op.tries, &e.to_string(), 9);
                if op.tries == 0 && op.kind == "append" {
                    sh.emit(Event::Notice(format!("The server didn't take a message for \u{201c}{folder}\u{201d}: {e}. Cosmos Mail keeps it and tries again.")));
                }
            }
            Err(imap::Error::No(_, text)) => {
                // the server refused for good: give the messages back and say so
                db.op_done(op.id);
                if let Some(f) = &row {
                    let ids: Vec<i64> = uids.iter().filter_map(|u| db.msg_by_uid(f.id, *u)).map(|m| m.id).collect();
                    db.unhide(&ids);
                }
                sh.emit(Event::Notice(format!("The server refused a change: {text}")));
                sh.emit(Event::Changed);
            }
            Err(e) => {
                if !conn.reused { db.op_retry(op.id, op.tries, &e.to_string(), 5); }
                return Err(e);
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- fetch thread (interactive)

fn fetch_thread(sh: Arc<Shared>, a: Account, rx: Receiver<Cmd>) {
    let Ok(mut db) = Db::open() else { return };
    let mut conn = Conn::default();
    let mut idle_since = Instant::now();
    while let Ok(cmd) = rx.recv() {
        // a connection unused for a while has likely been dropped by the server or a NAT: reconnect
        if idle_since.elapsed() > Duration::from_secs(600) { conn.drop_conn(); }
        for attempt in 0..2 {
            let r = match &cmd {
                Cmd::Body(id) => fetch_body(&sh, &a, &mut db, &mut conn, *id),
                Cmd::Search { folder, query, token } => search(&sh, &a, &mut db, &mut conn, *folder, query, *token),
                _ => Ok(()),
            };
            match r {
                Ok(()) => break,
                Err(e) => {
                    conn.drop_conn();
                    if attempt == 1 {
                        let e = e.to_string();
                        match &cmd {
                            Cmd::Body(id) => sh.emit(Event::BodyFailed(*id, e)),
                            Cmd::Search { token, .. } => sh.emit(Event::Search { token: *token, ids: Vec::new(), error: Some(e) }),
                            _ => {}
                        }
                    }
                }
            }
        }
        idle_since = Instant::now();
    }
}

fn fetch_body(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn, id: i64) -> Res<()> {
    if db.body(id).is_some() { sh.emit(Event::Body(id)); return Ok(()); }
    let gone = || sh.emit(Event::BodyFailed(id, "This message was moved or deleted on the server.".into()));
    let Some(m) = db.msg(id) else { gone(); return Ok(()) };
    let Some(f) = db.folder(m.folder) else { gone(); return Ok(()) };
    let c = conn.select(sh, a, &f.path, false)?;
    let got = c.uid_fetch(&m.uid.to_string(), "(UID BODY.PEEK[])")?;
    match got.iter().find(|g| g.uid() == Some(m.uid)).and_then(|g| g.section()) {
        Some(raw) => { store_raw(db, id, raw); sh.emit(Event::Body(id)); sh.emit(Event::Changed); }
        None => gone(),
    }
    Ok(())
}

fn search(sh: &Shared, a: &Account, db: &mut Db, conn: &mut Conn, folder: i64, q: &str, token: u64) -> Res<()> {
    let Some(f) = db.folder(folder) else { sh.emit(Event::Search { token, ids: Vec::new(), error: None }); return Ok(()) };
    let c = conn.select(sh, a, &f.path, false)?;
    let mut uids = if c.has("X-GM-EXT-1") { c.uid_search_text("X-GM-RAW", q) } else { c.uid_search_text("TEXT", q) }?;
    uids.sort_unstable();
    let newest: Vec<u32> = uids.iter().rev().take(200).copied().collect();
    let missing: Vec<u32> = newest.iter().copied().filter(|u| db.msg_by_uid(f.id, *u).is_none()).collect();
    if !missing.is_empty() {
        let items = header_items(c);
        let got = c.uid_fetch(&imap::to_set(&missing), &items)?;
        db.insert(f.id, &a.id, got.iter().filter_map(to_new).collect());
    }
    let ids = newest.iter().filter_map(|u| db.msg_by_uid(f.id, *u)).map(|m| m.id).collect();
    sh.emit(Event::Search { token, ids, error: None });
    Ok(())
}

// ---------------------------------------------------------------- push (IDLE)

fn idle_thread(sh: Arc<Shared>, a: Account, sync: Sender<Cmd>, stop: Arc<AtomicBool>, sock: Arc<Mutex<Option<TcpStream>>>) {
    ecoqos();
    let mut backoff = 30u64;
    while !stop.load(Ordering::Relaxed) {
        let clients = sh.clients.read().unwrap().clone();
        let r = (|| -> Result<(), String> {
            let mut c = account::open_imap(&a, &clients).map_err(|e| e.0)?;
            if !c.has("IDLE") {
                sh.set_status(&a.id, |s| s.push = false);
                return Err("no IDLE".into());
            }
            c.select("INBOX", true, None).map_err(|e| e.to_string())?;
            *sock.lock().unwrap() = c.socket();
            sh.set_status(&a.id, |s| s.push = true);
            backoff = 30;
            // catch up on anything that arrived while we were away
            let _ = sync.send(Cmd::SyncInbox);
            while !stop.load(Ordering::Relaxed) {
                // re-issue IDLE every 9 minutes: servers end it after 29, NATs drop silent TCP sooner
                if c.idle(Duration::from_secs(9 * 60)).map_err(|e| e.to_string())? {
                    let _ = sync.send(Cmd::SyncInbox);
                }
            }
            c.logout();
            Ok(())
        })();
        sh.set_status(&a.id, |s| s.push = false);
        *sock.lock().unwrap() = None;
        if stop.load(Ordering::Relaxed) { return; }
        if r.as_ref().is_err_and(|e| e == "no IDLE") { return; } // periodic sync covers this server
        if sh.status.lock().unwrap().get(&a.id).is_some_and(|s| s.auth_failed) { backoff = 1800; }
        // offline or dropped: wait (unparked early when the network changes)
        std::thread::park_timeout(Duration::from_secs(backoff));
        backoff = (backoff * 2).min(600);
    }
}

// ---------------------------------------------------------------- outbox

/// Clears the "on its way" mark, however the attempt ends.
struct Sending<'a>(&'a Shared);
impl Drop for Sending<'_> { fn drop(&mut self) { self.0.sending.store(0, Ordering::SeqCst); } }

fn outbox_thread(sh: Arc<Shared>, rx: Receiver<()>) {
    let Ok(db) = Db::open() else { return };
    // sent, but still in the outbox because the disk is full: never send these again
    let mut sent = std::collections::HashSet::new();
    loop {
        let due = db.outbox_due();
        for item in due {
            let Some(a) = sh.accounts.lock().unwrap().iter().find(|a| a.id == item.account).cloned() else { continue };
            let clients = sh.clients.read().unwrap().clone();
            // it may have been edited or deleted while the ones before it were sent
            sh.sending.store(item.id, Ordering::SeqCst);
            let _done = Sending(&sh);
            if !db.outbox_has(item.id) { continue; }
            if sent.contains(&item.id) { if db.outbox_done(item.id) { sent.remove(&item.id); } continue; }
            match account::send_smtp(&a, &clients, &item.rcpts, &item.raw) {
                Ok(warnings) => {
                    if !db.outbox_done(item.id) { sent.insert(item.id); }
                    if !a.server_saves_sent {
                        if let Some(sent) = db.folder_by_role(&a.id, "sent") {
                            db.push_op(&a.id, "append", serde_json::json!({"folder": sent.path, "flags": "\\Seen"}), Some(&item.raw), 0);
                        }
                    }
                    if let Some(orig) = item.reply_to.and_then(|id| db.msg(id)) {
                        db.set_answered(orig.id);
                        if let Some(f) = db.folder(orig.folder) {
                            db.push_op(&a.id, "flags", serde_json::json!({"folder": f.path, "uids": [orig.uid], "add": "\\Answered", "remove": ""}), None, 0);
                        }
                    }
                    if let Some((folder, uid)) = &item.draft_uid {
                        db.push_op(&a.id, "expunge", serde_json::json!({"folder": folder, "uids": [uid]}), None, 0);
                    }
                    for r in &item.rcpts { db.bump_contact(r, "", 3); }
                    sh.emit(Event::Sent { subject: item.subject.clone(), warnings });
                    sh.emit(Event::Changed);
                    sh.kick_ops(&a.id);
                }
                Err(e) => {
                    db.outbox_retry_later(item.id, item.tries, &e.msg, e.permanent);
                    sh.emit(Event::SendFailed { subject: item.subject.clone(), error: e.msg.clone(), permanent: e.permanent });
                    sh.emit(Event::Changed);
                }
            }
        }
        let wait = if db.outbox_count().0 > db.outbox_count().1 { Duration::from_secs(60) } else { Duration::from_secs(3600) };
        match rx.recv_timeout(wait) {
            Ok(()) | Err(RecvTimeoutError::Timeout) => { while rx.try_recv().is_ok() {} }
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    #[derive(Default)]
    struct Box_ { uidvalidity: u32, uidnext: u32, uids: Vec<u32> }
    #[derive(Default)]
    struct Server { boxes: HashMap<String, Box_>, log: Vec<String>, full: bool }

    /// A small IMAP server without extensions: SELECT, FETCH, SEARCH, STORE, COPY, EXPUNGE, APPEND.
    fn serve(s: TcpStream, state: Arc<Mutex<Server>>) {
        let mut r = BufReader::new(s.try_clone().unwrap());
        let mut w = s;
        w.write_all(b"* OK [CAPABILITY IMAP4rev1 UIDPLUS] hi\r\n").unwrap();
        let mut cur = String::new();
        let mut line = String::new();
        loop {
            line.clear();
            if r.read_line(&mut line).unwrap_or(0) == 0 { return; }
            let (tag, cmd) = line.trim_end().split_once(' ').unwrap();
            if let Some(n) = cmd.rsplit_once('{').and_then(|x| x.1.trim_end_matches('}').parse::<usize>().ok()) {
                w.write_all(b"+ go\r\n").unwrap();
                let mut b = vec![0; n + 2];
                r.read_exact(&mut b).unwrap();
            }
            let mut st = state.lock().unwrap();
            st.log.push(cmd.to_string());
            let words: Vec<&str> = cmd.split(' ').collect();
            let name = words.get(1).map(|w| w.trim_matches('"').to_string()).unwrap_or_default();
            let row = |i: usize, u: u32| format!("* {} FETCH (UID {u} FLAGS () INTERNALDATE \"01-Jan-2026 10:00:00 +0000\" RFC822.SIZE 9 BODY[HEADER.FIELDS (FROM)] {{31}}\r\nFrom: Max <max@example.com>\r\n\r\n)\r\n", i + 1);
            let mut out = String::new();
            let ok = match words[0] {
                "SELECT" | "EXAMINE" => match st.boxes.get(&name) {
                    Some(b) => { out += &format!("* {} EXISTS\r\n* OK [UIDVALIDITY {}] x\r\n* OK [UIDNEXT {}] x\r\n", b.uids.len(), b.uidvalidity, b.uidnext); cur = name; "OK done" }
                    None => { cur.clear(); "NO no such folder" }
                },
                "FETCH" => { let (a, b) = words[1].split_once(':').unwrap(); let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
                    for (i, u) in st.boxes[&cur].uids.iter().enumerate() { if (a..=b).contains(&(i + 1)) { out += &row(i, *u); } } "OK done" }
                "UID" if words[1] == "FETCH" => {
                    let set = words[2].replace('*', "900000");
                    for (i, u) in st.boxes[&cur].uids.iter().enumerate() { if imap::expand_set(&set).contains(u) { out += &row(i, *u); } }
                    "OK done"
                }
                "UID" if words[1] == "SEARCH" => { out = format!("* SEARCH {}\r\n", st.boxes[&cur].uids.iter().map(|u| u.to_string()).collect::<Vec<_>>().join(" ")); "OK done" }
                "APPEND" if st.full => "NO [OVERQUOTA] mailbox full",
                _ => "OK done",
            };
            drop(st);
            w.write_all(format!("{out}{tag} {ok}\r\n").as_bytes()).unwrap();
        }
    }

    struct T { sh: Arc<Shared>, rx: Receiver<Event>, a: Account, db: Db, conn: Conn, server: Arc<Mutex<Server>>, path: std::path::PathBuf }

    fn setup(name: &str, boxes: &[(&str, u32, u32, Vec<u32>)]) -> T {
        let server = Arc::new(Mutex::new(Server { boxes: boxes.iter().map(|(n, v, next, u)| (n.to_string(), Box_ { uidvalidity: *v, uidnext: *next, uids: u.clone() })).collect(), ..Default::default() }));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, _) = l.accept().unwrap();
        let st = server.clone();
        std::thread::spawn(move || serve(s, st));
        let e = Engine::new(SyncConfig::default(), OAuthClients::default(), || {});
        let path = std::env::temp_dir().join(format!("gm-sync-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut db = Db::open_at(&path).unwrap();
        let rows: Vec<_> = boxes.iter().map(|b| (b.0.to_string(), "/".to_string(), if b.0 == "INBOX" { "inbox".to_string() } else { String::new() }, false)).collect();
        db.set_folders("a", &rows);
        let conn = Conn { c: Some(Imap::plain(tcp).unwrap()), ..Default::default() };
        T { sh: e.shared.clone(), rx: e.events, a: Account { id: "a".into(), ..Default::default() }, db, conn, server, path }
    }

    impl T {
        fn sync(&mut self, folder: &str) -> Res<()> { let f = self.db.folder_by_path("a", folder).unwrap(); sync_folder(&self.sh, &self.a, &mut self.db, &mut self.conn, &f) }
        fn ops(&mut self) { run_ops(&self.sh, &self.a, &mut self.db, &mut self.conn).unwrap(); }
        fn uids(&self, folder: &str) -> Vec<u32> { self.db.uids(self.db.folder_by_path("a", folder).unwrap().id) }
        fn sent(&self, word: &str) -> usize { self.server.lock().unwrap().log.iter().filter(|l| l.contains(word)).count() }
    }
    impl Drop for T { fn drop(&mut self) { let _ = std::fs::remove_file(&self.path); } }

    #[test]
    fn first_mail_in_an_empty_inbox_is_new() {
        let mut t = setup("empty", &[("INBOX", 7, 1, vec![])]);
        t.sync("INBOX").unwrap();
        { let mut s = t.server.lock().unwrap(); let b = s.boxes.get_mut("INBOX").unwrap(); b.uids = vec![1]; b.uidnext = 2; }
        t.sync("INBOX").unwrap();
        assert_eq!(t.uids("INBOX"), [1]);
        // (the sample mail is older than two days on purpose: rows are new, but no late notification)
        assert!(!t.rx.try_iter().any(|e| matches!(e, Event::NewMail(_))));
        // everything deleted elsewhere
        t.server.lock().unwrap().boxes.get_mut("INBOX").unwrap().uids.clear();
        t.sync("INBOX").unwrap();
        assert!(t.uids("INBOX").is_empty());
    }

    #[test]
    fn older_mails_leave_no_gap() {
        let mut t = setup("older", &[("INBOX", 7, 1301, (1..=1300).collect())]);
        t.sync("INBOX").unwrap();
        assert_eq!(t.uids("INBOX").len(), 1000);
        // a server search brought in a very old one
        let f = t.db.folder_by_path("a", "INBOX").unwrap();
        t.db.insert(f.id, "a", vec![mime::summarize(3, b"Subject: x\r\n\r\n", vec![], 1, 1, None)]);
        load_older(&t.sh, &t.a, &mut t.db, &mut t.conn, &f).unwrap();
        assert_eq!(t.uids("INBOX").len(), 1300);
    }

    #[test]
    fn waiting_changes_never_hit_other_mails() {
        let mut t = setup("uidv", &[("INBOX", 7, 4, vec![1, 2, 3])]);
        t.sync("INBOX").unwrap();
        let f = t.db.folder_by_path("a", "INBOX").unwrap();
        let id = t.db.msg_by_uid(f.id, 2).unwrap().id;
        t.db.hide(&[id]);
        t.db.push_op("a", "expunge", serde_json::json!({"folder": "INBOX", "uids": [2]}), None, 0);
        t.server.lock().unwrap().boxes.get_mut("INBOX").unwrap().uidvalidity = 8;
        t.conn.selected = None;
        t.ops();
        assert_eq!((t.sent("STORE"), t.sent("EXPUNGE"), t.db.ops("a").len()), (0, 0, 0));
        assert_eq!(t.db.list(super::super::store::Scope::Folder(f.id), false, false, 9).len(), 3);
        // a change for a folder that is gone is dropped and doesn't stop the ones after it
        t.db.push_op("a", "flags", serde_json::json!({"folder": "Gone", "uids": [1], "add": "\\Seen", "remove": ""}), None, 0);
        t.db.push_op("a", "append", serde_json::json!({"folder": "INBOX", "flags": "\\Seen"}), Some(b"x"), 0);
        t.ops();
        assert_eq!((t.sent("APPEND"), t.db.ops("a").len()), (1, 0));
    }

    #[test]
    fn refused_draft_is_kept() {
        let mut t = setup("full", &[("Drafts", 7, 4, vec![])]);
        t.server.lock().unwrap().full = true;
        t.db.push_op("a", "append", serde_json::json!({"folder": "Drafts", "flags": "\\Draft"}), Some(b"my text"), 0);
        t.ops();
        assert!(t.rx.try_iter().any(|e| matches!(e, Event::Notice(n) if n.contains("mailbox full"))));
        let _ = t.db.c.execute("UPDATE ops SET next_try=0", []);
        let left = t.db.ops("a");
        assert_eq!((left.len(), left[0].raw.as_deref()), (1, Some(&b"my text"[..])));
        t.server.lock().unwrap().full = false;
        t.ops();
        assert!(t.db.ops("a").is_empty());
    }
}
