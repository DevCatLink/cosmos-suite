//! One worker per account while the app is open: a command thread (sync, download, flag, move,
//! send) with its own IMAP connection, and an IDLE thread watching the inbox. IDLE runs only while
//! the app is in the foreground; when it goes to the background the IDLE socket is shut down and the
//! thread sleeps on a condvar (no CPU, no network).

use std::collections::HashMap;
use std::net::Shutdown;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use galaxykit::jvm;
use mailengine::account::Account;
use mailengine::store::Store;
use mailengine::sync::Session;
use serde_json::json;

use crate::compose::PickedFile;

pub struct Outgoing {
    /// `Compose::id`, to find the message again when the server refuses it.
    pub id: u64,
    pub to: Vec<(String, String)>,
    pub cc: Vec<(String, String)>,
    pub bcc: Vec<(String, String)>,
    pub subject: String,
    pub text: String,
    pub in_reply_to: Option<String>,
    pub refs: Vec<String>,
    pub atts: Vec<PickedFile>,
}

pub enum Cmd {
    Sync { folder: String, prefetch: bool },
    Folders,
    Body { folder: String, uid: u32 },
    Flag { folder: String, uid: u32, flag: &'static str, on: bool },
    Move { folder: String, uid: u32, dest: String },
    /// To Trash; `forever` when it's already there or there is none (the user confirmed that).
    Delete { folder: String, uid: u32, forever: bool },
    Send(Box<Outgoing>),
    /// In the background: no open connection.
    Disconnect,
}

#[derive(Debug)]
pub enum Ev {
    Changed { acct: String },
    Body { acct: String, folder: String, uid: u32, raw: Result<Vec<u8>, String> },
    Error { acct: String, msg: String, auth: bool },
    Sent { id: u64, ok: bool, msg: String },
    Busy { acct: String, on: bool },
}

#[derive(Default)]
struct IdleCtl { run: Mutex<bool>, quit: AtomicBool, cv: Condvar, sock: Mutex<Option<std::net::TcpStream>> }

struct W { tx: Sender<Cmd>, idle: Arc<IdleCtl>, account: Account }

pub struct Workers {
    files: PathBuf,
    map: HashMap<String, W>,
    events: Arc<Mutex<Vec<Ev>>>,
    foreground: bool,
    pub stats: Arc<Mutex<Stats>>,
}

#[derive(Default, Clone)]
pub struct Stats { pub syncs: u64, pub idle_wakeups: u64, pub connects: u64, pub bodies: u64 }

pub fn password(id: &str) -> Option<String> {
    jvm::ui_call("secret_get", json!({ "id": id }))["value"].as_str().map(String::from)
}

impl Workers {
    pub fn new(files: PathBuf) -> Workers {
        Workers { files, map: HashMap::new(), events: Arc::default(), foreground: true, stats: Arc::default() }
    }

    /// Start workers for new or changed accounts, stop removed ones.
    pub fn ensure(&mut self, accounts: &[Account]) {
        let keep: Vec<&str> = accounts.iter().filter(|a| a.enabled).map(|a| a.id.as_str()).collect();
        let gone: Vec<String> = self.map.iter().filter(|(k, w)| !keep.contains(&k.as_str()) || !accounts.iter().any(|a| a.id == **k && a.imap_host == w.account.imap_host && a.imap_user == w.account.imap_user)).map(|(k, _)| k.clone()).collect();
        for k in gone { if let Some(w) = self.map.remove(&k) { stop_idle(&w.idle, true); } }
        for a in accounts.iter().filter(|a| a.enabled) {
            if self.map.contains_key(&a.id) { continue; }
            let w = self.spawn(a.clone());
            self.map.insert(a.id.clone(), w);
        }
    }

    fn spawn(&self, a: Account) -> W {
        let (tx, rx) = channel::<Cmd>();
        let idle = Arc::new(IdleCtl::default());
        *idle.run.lock().unwrap() = self.foreground;
        let (files, events, stats) = (self.files.clone(), self.events.clone(), self.stats.clone());
        let (acct, ctl) = (a.clone(), idle.clone());
        std::thread::Builder::new().name("mail-cmd".into()).spawn(move || {
            let store = Store::new(&files);
            let mut sess: Option<Session> = None;
            let push = |e: Ev| { events.lock().unwrap().push(e); jvm::repaint(); };
            for cmd in rx {
                if ctl.quit.load(Ordering::Acquire) { break; }
                if let Cmd::Disconnect = cmd {
                    if let Some(mut s) = sess.take() { s.c.logout(); }
                    continue;
                }
                let Some(pw) = password(&acct.id) else {
                    let (id, msg) = (acct.id.clone(), "Sign in again: the saved app password is missing".to_string());
                    push(match cmd {
                        Cmd::Send(o) => Ev::Sent { id: o.id, ok: false, msg },
                        Cmd::Body { folder, uid } => Ev::Body { acct: id, folder, uid, raw: Err(msg) },
                        _ => Ev::Error { acct: id, msg, auth: true },
                    });
                    continue;
                };
                if let Cmd::Send(o) = cmd {
                    let id = o.id;
                    let r = send(&acct, &pw, &store, *o);
                    push(match r { Ok(msg) => Ev::Sent { id, ok: true, msg }, Err(msg) => Ev::Sent { id, ok: false, msg } });
                    continue;
                }
                push(Ev::Busy { acct: acct.id.clone(), on: true });
                let (mut result, mut auth) = (Err(String::new()), false);
                for _ in 0..2 {
                    if sess.is_none() {
                        stats.lock().unwrap().connects += 1;
                        match Session::open(&acct, &pw) {
                            Ok(s) => sess = Some(s),
                            Err((msg, refused)) => { (result, auth) = (Err(msg), refused); break; }
                        }
                    }
                    let s = sess.as_mut().unwrap();
                    result = run(s, &store, &acct, &cmd, &stats);
                    if result.is_ok() { break; }
                    sess = None; // broken connection: reconnect once
                }
                push(Ev::Busy { acct: acct.id.clone(), on: false });
                match (&cmd, result) {
                    (Cmd::Body { folder, uid }, r) => push(Ev::Body { acct: acct.id.clone(), folder: folder.clone(), uid: *uid, raw: r.map(|o| o.unwrap_or_default()) }),
                    (_, Ok(_)) => push(Ev::Changed { acct: acct.id.clone() }),
                    (_, Err(msg)) => push(Ev::Error { acct: acct.id.clone(), msg, auth }),
                }
            }
            // removed: what a running command wrote since then goes, too
            if ctl.quit.load(Ordering::Acquire) { store.remove_account(&acct.id); }
        }).ok();
        // IDLE thread: inbox push while the app is in the foreground
        let (ctl, txi, acct, stats2) = (idle.clone(), tx.clone(), a.clone(), self.stats.clone());
        std::thread::Builder::new().name("mail-idle".into()).spawn(move || {
            const FIRST_WAIT: u64 = 5;
            let mut backoff = FIRST_WAIT;
            let mut missed = false; // no connection for a while: look for mail that came meanwhile
            loop {
                {
                    let mut run = ctl.run.lock().unwrap();
                    while !*run && !ctl.quit.load(Ordering::Acquire) { missed = false; run = ctl.cv.wait(run).unwrap(); } // (coming back syncs anyway)
                }
                if ctl.quit.load(Ordering::Acquire) { return; }
                let Some(pw) = password(&acct.id) else { return };
                let Ok(mut s) = Session::open(&acct, &pw) else {
                    missed = true;
                    ctl.pause(&mut backoff);
                    continue;
                };
                *ctl.sock.lock().unwrap() = s.socket();
                if missed && txi.send(Cmd::Sync { folder: "INBOX".into(), prefetch: false }).is_err() { return; }
                missed = true;
                if !s.c.has("IDLE") {
                    // no push on this server: look every 5 minutes
                    ctl.sock.lock().unwrap().take();
                    s.c.logout();
                    ctl.pause(&mut 300);
                    continue;
                }
                let mut lost = false;
                loop {
                    if !*ctl.run.lock().unwrap() { break; }
                    // Servers drop IDLE after 30 min; 25 min keeps one wakeup per 25 min at most.
                    match s.idle("INBOX", Duration::from_secs(25 * 60)) {
                        Ok(true) => {
                            stats2.lock().unwrap().idle_wakeups += 1;
                            if txi.send(Cmd::Sync { folder: "INBOX".into(), prefetch: false }).is_err() { return; }
                        }
                        Ok(false) => {}
                        Err(_) => { lost = true; break; }
                    }
                    backoff = FIRST_WAIT;
                }
                *ctl.sock.lock().unwrap() = None;
                if lost { ctl.pause(&mut backoff); }
            }
        }).ok();
        W { tx, idle, account: a }
    }

    /// False: this account has no worker (it was removed or switched off).
    pub fn send(&self, acct: &str, cmd: Cmd) -> bool { self.map.get(acct).is_some_and(|w| w.tx.send(cmd).is_ok()) }

    pub fn all(&self, f: impl Fn() -> Cmd) { for w in self.map.values() { let _ = w.tx.send(f()); } }

    /// IDLE only while visible.
    pub fn set_foreground(&mut self, on: bool) {
        if self.foreground == on { return; }
        self.foreground = on;
        for w in self.map.values() {
            if on { *w.idle.run.lock().unwrap() = true; w.idle.cv.notify_all(); } else { stop_idle(&w.idle, false); let _ = w.tx.send(Cmd::Disconnect); }
        }
    }

    /// Another network (Wi-Fi to mobile data …): connections made over the old one are dead without saying so.
    pub fn network_changed(&self) {
        for w in self.map.values() {
            if let Some(s) = w.idle.sock.lock().unwrap().take() { let _ = s.shutdown(Shutdown::Both); }
            w.idle.cv.notify_all();
            let _ = w.tx.send(Cmd::Disconnect);
        }
    }

    pub fn take(&self) -> Vec<Ev> { std::mem::take(&mut *self.events.lock().unwrap()) }
}

impl IdleCtl {
    /// Wait before the next try, twice as long each time. Ends early when anything changes.
    fn pause(&self, secs: &mut u64) {
        let run = self.run.lock().unwrap();
        if *run { let _ = self.cv.wait_timeout(run, Duration::from_secs(*secs)).unwrap(); }
        *secs = (*secs * 2).min(900);
    }
}

/// Pause IDLE (background) or end the thread for good (account removed).
fn stop_idle(c: &IdleCtl, forever: bool) {
    if forever { c.quit.store(true, Ordering::Release); }
    *c.run.lock().unwrap() = false;
    if let Some(s) = c.sock.lock().unwrap().take() { let _ = s.shutdown(Shutdown::Both); }
    c.cv.notify_all();
}

fn trash_of(store: &Store, acct: &str) -> Option<String> { store.folders(acct).into_iter().find(|f| f.role == "trash").map(|f| f.name) }

fn run(s: &mut Session, store: &Store, a: &Account, cmd: &Cmd, stats: &Mutex<Stats>) -> Result<Option<Vec<u8>>, String> {
    match cmd {
        Cmd::Folders => { s.list_folders(store, &a.id)?; }
        Cmd::Sync { folder, prefetch } => {
            if store.folders(&a.id).is_empty() { s.list_folders(store, &a.id)?; }
            s.sync_folder(store, &a.id, folder, 100)?;
            stats.lock().unwrap().syncs += 1;
            if *prefetch {
                // previews for the newest messages (Wi-Fi only; small ones)
                let want: Vec<u32> = store.folder(&a.id, folder).msgs.iter().take(20)
                    .filter(|m| m.snippet.is_empty() && m.size < 300_000 && !store.has_body(&a.id, folder, m.uid)).map(|m| m.uid).collect();
                for uid in want { if s.fetch_body(store, &a.id, folder, uid).is_err() { break; } }
            }
        }
        Cmd::Body { folder, uid } => { stats.lock().unwrap().bodies += 1; return s.fetch_body(store, &a.id, folder, *uid).map(Some); }
        Cmd::Flag { folder, uid, flag, on } => s.set_flag(store, &a.id, folder, *uid, flag, *on)?,
        Cmd::Move { folder, uid, dest } => s.move_to(store, &a.id, folder, *uid, dest)?,
        Cmd::Delete { folder, uid, forever } => {
            if store.folders(&a.id).is_empty() { s.list_folders(store, &a.id)?; }
            let trash = trash_of(store, &a.id);
            if !forever && trash.as_ref().is_none_or(|t| t == folder) { return Err("There is no Trash folder to move this to. Delete it again to remove it for good.".into()); }
            s.delete(store, &a.id, folder, *uid, trash.as_deref())?
        }
        Cmd::Send(_) | Cmd::Disconnect => {}
    }
    Ok(None)
}

/// Build (reading attachments from their content URIs) and send one message.
fn send(a: &Account, pw: &str, store: &Store, o: Outgoing) -> Result<String, String> {
    use mailengine::mime;
    let mut atts = Vec::new();
    for f in &o.atts {
        let data = match &f.data {
            Some(d) => d.to_vec(), // from the forwarded message
            None => jvm::ui_bytes("read_uri", json!({ "uri": f.uri, "max": 25u64 << 20 })).ok_or_else(|| format!("Can't read {} (attachments must be under 25 MB)", f.name))?,
        };
        atts.push((f.name.clone(), f.mime.clone(), data));
    }
    let html = format!("<div style=\"white-space:pre-wrap\">{}</div>", escape(&o.text));
    let raw = mime::build(mime::Outgoing {
        from: (&a.name, &a.email), to: o.to.clone(), cc: o.cc.clone(), bcc: Vec::new(), subject: &o.subject, text: o.text.clone(), html,
        in_reply_to: o.in_reply_to.clone(), references: o.refs.clone(), attachments: atts, msgid: mime::new_msgid(&a.email),
    });
    let rcpts: Vec<String> = o.to.iter().chain(&o.cc).chain(&o.bcc).map(|p| p.1.clone()).collect();
    let (refused, filed) = mailengine::sync::send(a, pw, store, &rcpts, &raw)?;
    let mut msg = if refused.is_empty() { "Sent".to_string() } else { format!("Sent, but refused for: {}", refused.join(", ")) };
    if !filed { msg += ". No copy could be saved in the Sent folder"; }
    Ok(msg)
}

fn escape(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") }
