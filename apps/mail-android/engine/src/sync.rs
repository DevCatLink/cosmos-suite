//! Talking to the server for the phone: fetch new headers, keep flags in step, download a message,
//! flag/move/delete, send. Blocking calls; the UI runs them on worker threads, the background job
//! runs `check_inbox` only.

use crate::account::{self, Account};
use crate::imap::{self, Imap};
use crate::mime;
use crate::store::{FolderCache, FolderInfo, Head, Store, KEEP};

pub const HEADER_ITEMS: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER.FIELDS (FROM TO CC SUBJECT DATE MESSAGE-ID IN-REPLY-TO REFERENCES CONTENT-TYPE)])";

/// A signed-in IMAP connection that remembers the selected folder.
pub struct Session { pub c: Imap, selected: Option<String> }

impl Session {
    pub fn open(a: &Account, password: &str) -> Result<Session, (String, bool)> {
        account::open_imap(a, password).map(|c| Session { c, selected: None })
    }

    fn select(&mut self, folder: &str) -> Result<imap::Selected, String> {
        let s = self.c.select(folder, false, None).map_err(|e| e.to_string())?;
        self.selected = Some(folder.to_string());
        Ok(s)
    }

    /// Select `folder` for work on messages the phone already knows by their number.
    fn ensure(&mut self, store: &Store, acct: &str, folder: &str) -> Result<(), String> {
        if self.selected.as_deref() == Some(folder) { return Ok(()); }
        let sel = self.select(folder)?;
        let known = store.folder(acct, folder).uidvalidity;
        if known != 0 && known != sel.uidvalidity {
            // the same number is another message now
            self.sync_folder(store, acct, folder, 100)?;
            return Err("This folder was rebuilt on the server. The list is up to date again, please try once more.".into());
        }
        Ok(())
    }

    pub fn socket(&self) -> Option<std::net::TcpStream> { self.c.socket() }

    pub fn list_folders(&mut self, store: &Store, acct: &str) -> Result<Vec<FolderInfo>, String> {
        let mut out: Vec<FolderInfo> = self.c.list().map_err(|e| e.to_string())?.into_iter()
            .filter(|f| !f.attrs.iter().any(|a| a.eq_ignore_ascii_case("\\Noselect") || a.eq_ignore_ascii_case("\\NonExistent")))
            .map(|f| FolderInfo { role: imap::role_of(&f).to_string(), name: f.name, delim: f.delim }).collect();
        let rank = |r: &str| ["inbox", "starred", "important", "drafts", "sent", "archive", "all", "junk", "trash"].iter().position(|x| *x == r).unwrap_or(99);
        out.sort_by(|a, b| rank(&a.role).cmp(&rank(&b.role)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
        store.save_folders(acct, &out);
        Ok(out)
    }

    /// New headers (returned, newest first), flag changes and removals for one folder.
    pub fn sync_folder(&mut self, store: &Store, acct: &str, folder: &str, first_fetch: u32) -> Result<Vec<Head>, String> {
        let sel = self.select(folder)?;
        let mut cache = store.folder(acct, folder);
        if cache.uidvalidity != sel.uidvalidity {
            if cache.uidvalidity != 0 { store.drop_bodies(acct, folder); }
            cache = FolderCache { uidvalidity: sel.uidvalidity, ..Default::default() };
        }
        let max = cache.msgs.first().map(|m| m.uid).unwrap_or(0);
        let fetched = if sel.exists == 0 { Vec::new() } else if max == 0 {
            self.c.fetch(&format!("{}:*", sel.exists.saturating_sub(first_fetch) + 1), HEADER_ITEMS).map_err(|e| e.to_string())?
        } else if sel.uidnext == 0 || sel.uidnext > max + 1 {
            self.c.uid_fetch(&format!("{}:*", max + 1), HEADER_ITEMS).map_err(|e| e.to_string())?
        } else { Vec::new() };
        let mut new: Vec<Head> = fetched.iter().filter_map(|f| {
            let uid = f.uid()?;
            if uid <= max { return None; } // "n:*" always returns the last message
            let header = f.section().unwrap_or_default();
            let date = f.get("INTERNALDATE").and_then(|v| v.text()).and_then(|s| crate::util::parse_internaldate(&s)).unwrap_or(0);
            let size = f.get("RFC822.SIZE").and_then(|v| v.num()).unwrap_or(0) as u32;
            Some(Head::from_new(mime::summarize(uid, header, f.flags(), size, date, None)))
        }).collect();
        new.sort_by(|a, b| b.uid.cmp(&a.uid));
        // flags + removals for what we already have
        if let Some(lo) = cache.msgs.last().map(|m| m.uid) {
            let got = self.c.uid_fetch(&format!("{lo}:{max}"), "(UID FLAGS)").map_err(|e| e.to_string())?;
            let flags: std::collections::HashMap<u32, Vec<String>> = got.iter().filter_map(|f| Some((f.uid()?, f.flags()))).collect();
            cache.msgs.retain(|m| flags.contains_key(&m.uid));
            for m in &mut cache.msgs {
                let f = &flags[&m.uid];
                let has = |x: &str| f.iter().any(|y| y.eq_ignore_ascii_case(x));
                (m.seen, m.flagged, m.answered) = (has("\\Seen"), has("\\Flagged"), has("\\Answered"));
            }
        }
        let mut all = new.clone();
        all.append(&mut cache.msgs);
        all.truncate(KEEP);
        cache.msgs = all;
        cache.uidnext = sel.uidnext;
        cache.synced = crate::util::now();
        store.save_folder(acct, folder, &cache);
        Ok(new)
    }

    /// The whole message (cached on disk); also fills in the list snippet.
    pub fn fetch_body(&mut self, store: &Store, acct: &str, folder: &str, uid: u32) -> Result<Vec<u8>, String> {
        if let Some(b) = store.body(acct, folder, uid) { return Ok(b); }
        self.ensure(store, acct, folder)?;
        let got = self.c.uid_fetch(&uid.to_string(), "(UID BODY.PEEK[])").map_err(|e| e.to_string())?;
        let raw = got.iter().find(|f| f.uid() == Some(uid)).and_then(|f| f.section()).map(|b| b.to_vec())
            .ok_or("The message is no longer on the server")?;
        store.save_body(acct, folder, uid, &raw);
        let snippet = mime::snippet(&mime::plain_text(&mime::parse_body(&raw)));
        let mut cache = store.folder(acct, folder);
        if let Some(m) = cache.msgs.iter_mut().find(|m| m.uid == uid) { m.snippet = snippet; store.save_folder(acct, folder, &cache); }
        Ok(raw)
    }

    pub fn set_flag(&mut self, store: &Store, acct: &str, folder: &str, uid: u32, flag: &str, on: bool) -> Result<(), String> {
        self.ensure(store, acct, folder)?;
        self.c.uid_store(&uid.to_string(), if on { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" }, &format!("({flag})")).map_err(|e| e.to_string())?;
        let mut cache = store.folder(acct, folder);
        if let Some(m) = cache.msgs.iter_mut().find(|m| m.uid == uid) {
            match flag { "\\Seen" => m.seen = on, "\\Flagged" => m.flagged = on, "\\Answered" => m.answered = on, _ => {} }
            store.save_folder(acct, folder, &cache);
        }
        Ok(())
    }

    /// Move to another folder (Archive, Trash …).
    pub fn move_to(&mut self, store: &Store, acct: &str, folder: &str, uid: u32, dest: &str) -> Result<(), String> {
        self.ensure(store, acct, folder)?;
        self.c.uid_move(&uid.to_string(), dest).map_err(|e| e.to_string())?;
        drop_from_cache(store, acct, folder, uid);
        Ok(())
    }

    /// Delete: to Trash, or for good when already in Trash (or there is no Trash folder).
    pub fn delete(&mut self, store: &Store, acct: &str, folder: &str, uid: u32, trash: Option<&str>) -> Result<(), String> {
        match trash {
            Some(t) if t != folder => self.move_to(store, acct, folder, uid, t),
            _ => {
                self.ensure(store, acct, folder)?;
                self.c.uid_store(&uid.to_string(), "+FLAGS.SILENT", "(\\Deleted)").map_err(|e| e.to_string())?;
                self.c.expunge(&uid.to_string()).map_err(|e| e.to_string())?;
                drop_from_cache(store, acct, folder, uid);
                Ok(())
            }
        }
    }

    /// Wait for changes in `folder` (IMAP IDLE). Another thread ends it by shutting down `socket()`.
    pub fn idle(&mut self, folder: &str, max: std::time::Duration) -> Result<bool, String> {
        if self.selected.as_deref() != Some(folder) { self.select(folder)?; }
        self.c.idle(max).map_err(|e| e.to_string())
    }

    pub fn append(&mut self, folder: &str, flags: &str, raw: &[u8]) -> Result<(), String> {
        self.c.append(folder, flags, raw).map(|_| ()).map_err(|e| e.to_string())
    }
}

fn drop_from_cache(store: &Store, acct: &str, folder: &str, uid: u32) {
    let mut cache = store.folder(acct, folder);
    cache.msgs.retain(|m| m.uid != uid);
    store.save_folder(acct, folder, &cache);
}

/// Send, then file a copy in Sent unless the provider does that itself.
/// Ok = refused recipients (if any) and whether the copy is where it belongs.
pub fn send(a: &Account, password: &str, store: &Store, rcpts: &[String], raw: &[u8]) -> Result<(Vec<String>, bool), String> {
    let refused = account::send_smtp(a, password, rcpts, raw).map_err(|e| e.to_string())?;
    Ok((refused, a.server_saves_sent || file_sent(a, password, store, raw).is_ok()))
}

fn file_sent(a: &Account, password: &str, store: &Store, raw: &[u8]) -> Result<(), String> {
    let mut s = Session::open(a, password).map_err(|e| e.0)?;
    let mut folders = store.folders(&a.id);
    if folders.is_empty() { folders = s.list_folders(store, &a.id)?; }
    let sent = folders.into_iter().find(|f| f.role == "sent").ok_or("This account has no Sent folder")?;
    s.append(&sent.name, "(\\Seen)", raw)?;
    s.c.logout();
    Ok(())
}

/// Background check (JobScheduler): new unread inbox messages since the last check, per account.
/// The very first check of an account only fills the cache (no flood of notifications).
pub fn check_inbox(store: &Store, a: &Account, password: &str) -> Result<Vec<Head>, String> {
    let before = store.folder(&a.id, "INBOX");
    let mut s = Session::open(a, password).map_err(|e| e.0)?;
    if store.folders(&a.id).is_empty() { let _ = s.list_folders(store, &a.id); }
    let new = s.sync_folder(store, &a.id, "INBOX", 50)?;
    s.c.logout();
    // (the first mail in an empty inbox counts, a list the server numbered anew doesn't)
    let known = before.synced > 0 && before.uidvalidity == store.folder(&a.id, "INBOX").uidvalidity;
    Ok(if known { new.into_iter().filter(|h| !h.seen).collect() } else { Vec::new() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpStream;
    use std::sync::{Arc, Mutex};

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
                "FETCH" => { let (a, b) = words[1].split_once(':').unwrap(); let b = b.replace('*', "900000"); let (a, b): (usize, usize) = (a.parse().unwrap(), b.parse().unwrap());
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

    fn setup(name: &str, uids: Vec<u32>) -> (Session, Store, Arc<Mutex<Server>>) {
        let uidnext = uids.last().map_or(1, |u| u + 1);
        let server = Arc::new(Mutex::new(Server { boxes: [("INBOX".to_string(), Box_ { uidvalidity: 7, uidnext, uids })].into(), ..Default::default() }));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        let (s, st) = (l.accept().unwrap().0, server.clone());
        std::thread::spawn(move || serve(s, st));
        let dir = std::env::temp_dir().join(format!("gm-phone-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        (Session { c: Imap::plain(tcp).unwrap(), selected: None }, Store::new(&dir), server)
    }

    #[test]
    fn new_and_removed_mails() {
        let (mut s, store, server) = setup("sync", vec![]);
        assert!(s.sync_folder(&store, "a", "INBOX", 50).unwrap().is_empty());
        { let mut st = server.lock().unwrap(); let b = st.boxes.get_mut("INBOX").unwrap(); b.uids = vec![1, 2]; b.uidnext = 3; }
        assert_eq!(s.sync_folder(&store, "a", "INBOX", 50).unwrap().len(), 2);
        assert!(s.sync_folder(&store, "a", "INBOX", 50).unwrap().is_empty());
        server.lock().unwrap().boxes.get_mut("INBOX").unwrap().uids = vec![2];
        s.sync_folder(&store, "a", "INBOX", 50).unwrap();
        assert_eq!(store.folder("a", "INBOX").msgs.iter().map(|m| m.uid).collect::<Vec<_>>(), [2]);
        let _ = std::fs::remove_dir_all(store.root().parent().unwrap());
    }

    #[test]
    fn renumbered_folder() {
        let (mut s, store, server) = setup("uidv", vec![1, 2, 3]);
        s.sync_folder(&store, "a", "INBOX", 50).unwrap();
        store.save_body("a", "INBOX", 2, b"old");
        store.save_body("a", "Other", 2, b"other folder");
        { let mut st = server.lock().unwrap(); let b = st.boxes.get_mut("INBOX").unwrap(); b.uidvalidity = 8; b.uids = vec![1, 2]; }
        s.selected = None; // a new connection
        assert!(s.set_flag(&store, "a", "INBOX", 2, "\\Seen", true).is_err());
        assert!(s.delete(&store, "a", "INBOX", 3, None).is_ok()); // the list is the new one now
        assert!(!server.lock().unwrap().log.iter().any(|l| l.starts_with("UID STORE 2 ")));
        assert!(!store.has_body("a", "INBOX", 2) && store.has_body("a", "Other", 2));
        let _ = std::fs::remove_dir_all(store.root().parent().unwrap());
    }

    #[test]
    fn folder_names() {
        let f = |name: &str, delim: &str| FolderInfo { name: name.into(), role: String::new(), delim: delim.into() }.label();
        assert_eq!((f("Work/Bills", "/").as_str(), f("Notes", "").as_str()), ("Bills", "Notes"));
    }
}
