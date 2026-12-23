//! Local cache: one SQLite file (WAL) in %LOCALAPPDATA%\GalaxyStudio\Mail\mail.db.
//! Headers of synced folders, bodies fetched on demand, an FTS5 index for instant local search,
//! the offline queue (pending IMAP changes), the outbox, local drafts and recent contacts.
//! Every thread opens its own connection; WAL lets the UI read while a sync writes.

use rusqlite::{Connection, params};

pub struct Db { pub c: Connection }

#[derive(Clone, Debug, Default)]
pub struct FolderRow {
    pub id: i64,
    pub account: String,
    pub path: String,
    pub delim: String,
    pub role: String,
    pub uidvalidity: u32,
    pub uidnext: u32,
    pub modseq: u64,
    pub synced_at: i64,
    pub noselect: bool,
}

impl FolderRow {
    /// Last path element ("[Gmail]/Sent Mail" → "Sent Mail").
    pub fn leaf(&self) -> &str {
        if self.delim.is_empty() { &self.path } else { self.path.rsplit(self.delim.as_str()).next().unwrap_or(&self.path) }
    }
    pub fn depth(&self) -> usize { if self.delim.is_empty() { 0 } else { self.path.matches(self.delim.as_str()).count() } }
}

#[derive(Clone, Debug, Default)]
pub struct Msg {
    pub id: i64,
    pub folder: i64,
    pub uid: u32,
    pub account: String,
    pub msgid: String,
    pub thread: String,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: i64,
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub attach: bool,
    pub size: u32,
    pub snippet: String,
    pub has_body: bool,
    pub refs: String,
}

/// New header row from a sync.
pub struct NewMsg {
    pub uid: u32,
    pub msgid: String,
    pub thread: String,
    pub subject: String,
    pub from_name: String,
    pub from_addr: String,
    pub to: String,
    pub cc: String,
    pub date: i64,
    pub flags: Vec<String>,
    pub attach: bool,
    pub size: u32,
    pub in_reply_to: String,
    pub refs: String,
}

pub struct Op { pub id: i64, pub kind: String, pub data: serde_json::Value, pub raw: Option<Vec<u8>>, pub tries: i64 }

pub struct OutboxItem { pub id: i64, pub account: String, pub raw: Vec<u8>, pub rcpts: Vec<String>, pub subject: String, pub tries: i64, pub error: String, pub created: i64, pub reply_to: Option<i64>, pub draft_uid: Option<(String, u32)> }

const MSG_COLS: &str = "id, folder, uid, account, msgid, thread, subject, from_name, from_addr, to_list, cc_list, date, seen, flagged, answered, draft, attach, size, snippet, has_body, refs";

fn msg_of(r: &rusqlite::Row) -> rusqlite::Result<Msg> {
    Ok(Msg {
        id: r.get(0)?, folder: r.get(1)?, uid: r.get(2)?, account: r.get(3)?, msgid: r.get(4)?, thread: r.get(5)?,
        subject: r.get(6)?, from_name: r.get(7)?, from_addr: r.get(8)?, to: r.get(9)?, cc: r.get(10)?, date: r.get(11)?,
        seen: r.get(12)?, flagged: r.get(13)?, answered: r.get(14)?, draft: r.get(15)?, attach: r.get(16)?, size: r.get(17)?,
        snippet: r.get(18)?, has_body: r.get(19)?, refs: r.get(20)?,
    })
}

fn folder_of(r: &rusqlite::Row) -> rusqlite::Result<FolderRow> {
    Ok(FolderRow { id: r.get(0)?, account: r.get(1)?, path: r.get(2)?, delim: r.get(3)?, role: r.get(4)?, uidvalidity: r.get(5)?, uidnext: r.get(9)?,
        modseq: r.get::<_, i64>(6)? as u64, synced_at: r.get(7)?, noselect: r.get(8)? })
}
const FOLDER_COLS: &str = "id, account, path, delim, role, uidvalidity, modseq, synced_at, noselect, uidnext";

/// What the message list shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope { Unified, Flagged, Folder(i64) }

pub fn db_path() -> std::path::PathBuf { super::data_dir().join("mail.db") }

impl Db {
    pub fn open() -> Result<Db, String> {
        let _ = std::fs::create_dir_all(super::data_dir());
        Self::open_at(&db_path())
    }

    /// The first open of the app: a damaged file is set aside (mail.damaged.db) and a new cache started,
    /// so the app always comes up; the mails themselves are on the server. True = that happened.
    pub fn open_or_reset(path: &std::path::Path) -> Result<(Db, bool), String> {
        if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
        let ok = |db: &Db| -> bool {
            let r = db.c.query_row("SELECT (SELECT COUNT(*) FROM folders) + (SELECT COUNT(*) FROM drafts) + (SELECT COUNT(*) FROM outbox) + (SELECT IFNULL(MAX(id),0) FROM messages)", [], |r| r.get::<_, i64>(0));
            !matches!(r, Err(rusqlite::Error::SqliteFailure(e, _)) if damaged(e.code))
        };
        let first = Self::open_at(path);
        let bad = match &first {
            Ok(db) => !ok(db),
            // (open_at only keeps the text, so ask once more for the code)
            Err(_) => Connection::open(path).and_then(|c| c.execute_batch(SCHEMA)).err().and_then(|e| e.sqlite_error_code()).is_some_and(damaged),
        };
        if !bad { return first.map(|db| (db, false)); }
        drop(first);
        let aside = path.with_extension("damaged.db");
        for ext in ["", "-wal", "-shm"] {
            let f = |p: &std::path::Path| std::path::PathBuf::from(format!("{}{ext}", p.display()));
            let _ = std::fs::remove_file(f(&aside));
            if f(path).exists() { std::fs::rename(f(path), f(&aside)).map_err(|e| format!("The mail cache is damaged and can't be set aside: {e}"))?; }
        }
        Self::open_at(path).map(|db| (db, true))
    }

    /// All rows of a query; empty when it fails.
    fn rows<T>(&self, sql: &str, p: impl rusqlite::Params, f: impl FnMut(&rusqlite::Row) -> rusqlite::Result<T>) -> Vec<T> {
        let Ok(mut st) = self.c.prepare_cached(sql) else { return Vec::new() };
        st.query_map(p, f).map(|r| r.flatten().collect()).unwrap_or_default()
    }

    /// Start a change that belongs together. Taking the write lock right away lets it wait for the other
    /// threads; a lock taken later fails at once when somebody else wrote in between.
    fn write(&mut self) -> Option<rusqlite::Transaction<'_>> {
        self.c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).ok()
    }

    pub fn open_at(path: &std::path::Path) -> Result<Db, String> {
        let c = Connection::open(path).map_err(|e| format!("Can't open the mail cache: {e}"))?;
        c.busy_timeout(std::time::Duration::from_secs(10)).ok();
        c.execute_batch(SCHEMA).map_err(|e| format!("Can't prepare the mail cache: {e}"))?;
        Ok(Db { c })
    }

    // ---------------------------------------------------------------- folders

    pub fn folders(&self) -> Vec<FolderRow> {
        self.rows(&format!("SELECT {FOLDER_COLS} FROM folders ORDER BY account, path"), [], folder_of)
    }

    pub fn folder(&self, id: i64) -> Option<FolderRow> {
        self.c.query_row(&format!("SELECT {FOLDER_COLS} FROM folders WHERE id=?"), [id], folder_of).ok()
    }

    pub fn folder_by_role(&self, account: &str, role: &str) -> Option<FolderRow> {
        self.c.query_row(&format!("SELECT {FOLDER_COLS} FROM folders WHERE account=? AND role=? ORDER BY length(path) LIMIT 1"), params![account, role], folder_of).ok()
    }

    pub fn folder_by_path(&self, account: &str, path: &str) -> Option<FolderRow> {
        self.c.query_row(&format!("SELECT {FOLDER_COLS} FROM folders WHERE account=? AND path=?"), params![account, path], folder_of).ok()
    }

    /// Replace an account's folder list with what the server reported (folders gone on the server
    /// lose their cached messages too).
    pub fn set_folders(&mut self, account: &str, list: &[(String, String, String, bool)]) {
        let Some(tx) = self.write() else { return };
        {
            let Ok(mut ins) = tx.prepare_cached("INSERT INTO folders(account, path, delim, role, noselect) VALUES (?,?,?,?,?)
                ON CONFLICT(account, path) DO UPDATE SET delim=excluded.delim, role=excluded.role, noselect=excluded.noselect") else { return };
            for (path, delim, role, nosel) in list { let _ = ins.execute(params![account, path, delim, role, nosel]); }
            let keep: std::collections::HashSet<&str> = list.iter().map(|f| f.0.as_str()).collect();
            let Ok(mut st) = tx.prepare_cached("SELECT id, path FROM folders WHERE account=?") else { return };
            let existing: Vec<(i64, String)> = st.query_map([account], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()).unwrap_or_default();
            for (id, path) in existing {
                if !keep.contains(path.as_str()) { delete_folder_tx(&tx, id); }
            }
        }
        let _ = tx.commit();
    }

    pub fn set_folder_state(&self, id: i64, uidvalidity: u32, uidnext: u32, modseq: u64) {
        let _ = self.c.execute("UPDATE folders SET uidvalidity=?, uidnext=?, modseq=?, synced_at=? WHERE id=?",
            params![uidvalidity, uidnext, modseq as i64, super::util::now(), id]);
    }

    /// UIDVALIDITY changed: every cached UID is meaningless now, and so are waiting changes that name one
    /// (run later, they could hit other messages).
    pub fn reset_folder(&mut self, id: i64) {
        let Some(tx) = self.write() else { return };
        let _ = tx.execute("DELETE FROM fts WHERE rowid IN (SELECT id FROM messages WHERE folder=?)", [id]);
        let _ = tx.execute("DELETE FROM bodies WHERE id IN (SELECT id FROM messages WHERE folder=?)", [id]);
        let _ = tx.execute("DELETE FROM messages WHERE folder=?", [id]);
        let _ = tx.execute("DELETE FROM ops WHERE kind!='append' AND account=(SELECT account FROM folders WHERE id=?1) AND json_extract(data,'$.folder')=(SELECT path FROM folders WHERE id=?1)", [id]);
        let _ = tx.execute("UPDATE folders SET uidvalidity=0, uidnext=0, modseq=0 WHERE id=?", [id]);
        let _ = tx.commit();
    }

    pub fn delete_account(&mut self, account: &str) {
        let ids: Vec<i64> = self.rows("SELECT id FROM folders WHERE account=?", [account], |r| r.get(0));
        let Some(tx) = self.write() else { return };
        for id in ids { delete_folder_tx(&tx, id); }
        for t in ["ops", "outbox"] { let _ = tx.execute(&format!("DELETE FROM {t} WHERE account=?"), [account]); }
        let _ = tx.commit();
    }

    /// (folder id → (unread, total)) for the drawer badges.
    pub fn counts(&self) -> std::collections::HashMap<i64, (u32, u32)> {
        self.rows("SELECT folder, SUM(seen=0), COUNT(*) FROM messages WHERE hidden=0 GROUP BY folder", [], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, u32>(1)?, r.get::<_, u32>(2)?)))).into_iter().collect()
    }

    // ---------------------------------------------------------------- messages

    pub fn uids(&self, folder: i64) -> Vec<u32> {
        self.rows("SELECT uid FROM messages WHERE folder=? ORDER BY uid", [folder], |r| r.get(0))
    }

    pub fn max_uid(&self, folder: i64) -> u32 {
        self.c.query_row("SELECT IFNULL(MAX(uid),0) FROM messages WHERE folder=?", [folder], |r| r.get(0)).unwrap_or(0)
    }

    pub fn min_uid(&self, folder: i64) -> u32 {
        self.c.query_row("SELECT IFNULL(MIN(uid),0) FROM messages WHERE folder=?", [folder], |r| r.get(0)).unwrap_or(0)
    }

    /// Insert headers; returns (row id, uid) of rows that were new.
    pub fn insert(&mut self, folder: i64, account: &str, list: Vec<NewMsg>) -> Vec<(i64, u32)> {
        let Some(tx) = self.write() else { return Vec::new() };
        // (the folder can be gone by now: account removed during a sync)
        if tx.query_row("SELECT 1 FROM folders WHERE id=?", [folder], |_| Ok(())).is_err() { return Vec::new(); }
        let mut out = Vec::new();
        {
            let Ok(mut ins) = tx.prepare_cached("INSERT OR IGNORE INTO messages(folder, uid, account, msgid, thread, subject, from_name, from_addr, to_list, cc_list, date, seen, flagged, answered, draft, attach, size, in_reply_to, refs)
                VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)") else { return Vec::new() };
            let Ok(mut fts) = tx.prepare_cached("INSERT INTO fts(rowid, subject, people, body) VALUES (?,?,?,'')") else { return Vec::new() };
            for m in list {
                let f = |n: &str| m.flags.iter().any(|x| x.eq_ignore_ascii_case(n));
                let n = ins.execute(params![folder, m.uid, account, m.msgid, m.thread, m.subject, m.from_name, m.from_addr, m.to, m.cc, m.date,
                    f("\\Seen"), f("\\Flagged"), f("\\Answered"), f("\\Draft"), m.attach, m.size, m.in_reply_to, m.refs]).unwrap_or(0);
                if n == 1 {
                    let id = tx.last_insert_rowid();
                    let _ = fts.execute(params![id, m.subject, format!("{} {} {} {}", m.from_name, m.from_addr, m.to, m.cc)]);
                    out.push((id, m.uid));
                }
            }
        }
        if tx.commit().is_ok() { out } else { Vec::new() }
    }

    /// Apply server flags (uid, flags) — local optimistic changes still queued in `ops` win.
    pub fn update_flags(&mut self, folder: i64, list: &[(u32, Vec<String>)]) -> usize {
        let mut waiting = std::collections::HashSet::new();
        for d in self.rows("SELECT o.data FROM ops o JOIN folders f ON f.account=o.account AND f.path=json_extract(o.data,'$.folder') WHERE o.kind='flags' AND f.id=?", [folder], |r| r.get::<_, String>(0)) {
            let d: serde_json::Value = serde_json::from_str(&d).unwrap_or_default();
            waiting.extend(d["uids"].as_array().into_iter().flatten().filter_map(|u| u.as_u64()).map(|u| u as u32));
        }
        let Some(tx) = self.write() else { return 0 };
        let mut n = 0;
        {
            let Ok(mut st) = tx.prepare_cached("UPDATE messages SET seen=?, flagged=?, answered=?, draft=? WHERE folder=? AND uid=? AND (seen!=? OR flagged!=? OR answered!=? OR draft!=?)") else { return 0 };
            for (uid, flags) in list.iter().filter(|x| !waiting.contains(&x.0)) {
                let f = |x: &str| flags.iter().any(|y| y.eq_ignore_ascii_case(x));
                let (s, fl, a, d) = (f("\\Seen"), f("\\Flagged"), f("\\Answered"), f("\\Draft"));
                n += st.execute(params![s, fl, a, d, folder, uid, s, fl, a, d]).unwrap_or(0);
            }
        }
        let _ = tx.commit();
        n
    }

    pub fn delete_uids(&mut self, folder: i64, uids: &[u32]) -> usize {
        if uids.is_empty() { return 0; }
        let Some(tx) = self.write() else { return 0 };
        let mut n = 0;
        {
            let Ok(mut sel) = tx.prepare_cached("SELECT id FROM messages WHERE folder=? AND uid=?") else { return 0 };
            for uid in uids {
                if let Ok(id) = sel.query_row(params![folder, uid], |r| r.get::<_, i64>(0)) {
                    delete_msg_tx(&tx, id);
                    n += 1;
                }
            }
        }
        let _ = tx.commit();
        n
    }

    pub fn msg(&self, id: i64) -> Option<Msg> {
        self.c.query_row(&format!("SELECT {MSG_COLS} FROM messages WHERE id=?"), [id], msg_of).ok()
    }

    pub fn msg_by_uid(&self, folder: i64, uid: u32) -> Option<Msg> {
        self.c.query_row(&format!("SELECT {MSG_COLS} FROM messages WHERE folder=? AND uid=?"), params![folder, uid], msg_of).ok()
    }

    /// The list for a scope, newest first.
    pub fn list(&self, scope: Scope, unread_only: bool, flagged_only: bool, limit: usize) -> Vec<Msg> {
        let mut w = String::from("hidden=0");
        match scope {
            Scope::Unified => w += " AND folder IN (SELECT id FROM folders WHERE role='inbox')",
            Scope::Flagged => w += " AND flagged=1 AND folder IN (SELECT id FROM folders WHERE role NOT IN ('trash','junk','all','starred','important'))",
            Scope::Folder(id) => w += &format!(" AND folder={id}"),
        }
        if unread_only { w += " AND seen=0"; }
        if flagged_only { w += " AND flagged=1"; }
        let sql = format!("SELECT {MSG_COLS} FROM messages WHERE {w} ORDER BY date DESC LIMIT {limit}");
        self.rows(&sql, [], msg_of)
    }

    /// Every message of a conversation in this account (not Trash/Spam unless that's where we are), oldest first.
    pub fn thread(&self, account: &str, thread: &str, include_folder: i64) -> Vec<Msg> {
        let sql = format!("SELECT {MSG_COLS} FROM messages WHERE account=? AND thread=? AND hidden=0 AND (folder=? OR folder NOT IN (SELECT id FROM folders WHERE role IN ('trash','junk','all'))) ORDER BY date");
        let mut v = self.rows(&sql, params![account, thread, include_folder], msg_of);
        // the same message can sit in two folders (e.g. a reply to yourself): show it once
        let mut seen = std::collections::HashSet::new();
        v.retain(|m| m.msgid.is_empty() || seen.insert(m.msgid.clone()));
        v
    }

    /// Local full-text search (FTS5, prefix match on every word).
    pub fn search(&self, q: &str, scope: Option<i64>, limit: usize) -> Vec<Msg> {
        let terms: Vec<String> = q.split_whitespace()
            .map(|t| t.chars().filter(|c| c.is_alphanumeric() || *c == '@' || *c == '.' || *c == '-' || *c == '_').collect::<String>())
            .filter(|t| !t.is_empty())
            .map(|t| format!("\"{}\"*", t.replace('"', "")))
            .collect();
        if terms.is_empty() { return Vec::new(); }
        let fq = terms.join(" ");
        let scope_sql = scope.map(|f| format!(" AND m.folder={f}")).unwrap_or_default();
        let sql = format!("SELECT {} FROM fts JOIN messages m ON m.id=fts.rowid WHERE fts MATCH ?1 AND m.hidden=0{scope_sql} ORDER BY m.date DESC LIMIT {limit}",
            MSG_COLS.split(", ").map(|c| format!("m.{c}")).collect::<Vec<_>>().join(", "));
        self.rows(&sql, [fq], msg_of)
    }

    /// One transaction for all of them ("Empty folder" can be thousands).
    fn set_all(&self, ids: &[i64], column: &str, on: bool) {
        let Ok(tx) = rusqlite::Transaction::new_unchecked(&self.c, rusqlite::TransactionBehavior::Immediate) else { return };
        if let Ok(mut st) = tx.prepare_cached(&format!("UPDATE messages SET {column}=? WHERE id=?")) {
            for id in ids { let _ = st.execute(params![on, id]); }
        }
        let _ = tx.commit();
    }

    pub fn set_seen(&self, ids: &[i64], seen: bool) { self.set_all(ids, "seen", seen); }
    pub fn set_flagged(&self, ids: &[i64], on: bool) { self.set_all(ids, "flagged", on); }
    pub fn set_answered(&self, id: i64) { let _ = self.c.execute("UPDATE messages SET answered=1 WHERE id=?", [id]); }
    /// Optimistically hide moved/deleted messages until the server confirms.
    pub fn hide(&self, ids: &[i64]) { self.set_all(ids, "hidden", true); }
    pub fn unhide(&self, ids: &[i64]) { self.set_all(ids, "hidden", false); }

    // ---------------------------------------------------------------- bodies

    pub fn body(&self, id: i64) -> Option<Vec<u8>> {
        self.c.query_row("SELECT raw FROM bodies WHERE id=?", [id], |r| r.get(0)).ok()
    }

    pub fn store_body(&self, id: i64, raw: &[u8], snippet: &str, text: &str, attach: bool) {
        // (the message may have been deleted while its text was on the way)
        let n = self.c.execute("INSERT OR REPLACE INTO bodies(id, raw, fetched_at) SELECT id, ?2, ?3 FROM messages WHERE id=?1", params![id, raw, super::util::now()]);
        if n != Ok(1) { return; }
        let _ = self.c.execute("UPDATE messages SET has_body=1, snippet=?, attach=? WHERE id=?", params![snippet, attach, id]);
        let _ = self.c.execute("UPDATE fts SET body=? WHERE rowid=?", params![text, id]);
    }

    /// Newest messages of a folder without a body yet (prefetch for snippets and instant opening).
    pub fn missing_bodies(&self, folder: i64, n: usize, max_size: u32) -> Vec<(i64, u32)> {
        self.rows("SELECT id, uid FROM messages WHERE folder=? AND has_body=0 AND hidden=0 AND size<=? ORDER BY date DESC LIMIT ?", params![folder, max_size, n as i64], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    /// Keep the body cache under `max_bytes` (oldest fetched go first; headers stay).
    pub fn trim_bodies(&self, max_bytes: i64) {
        let total: i64 = self.c.query_row("SELECT IFNULL(SUM(length(raw)),0) FROM bodies", [], |r| r.get(0)).unwrap_or(0);
        if total <= max_bytes { return; }
        let mut excess = total - max_bytes * 9 / 10;
        let rows: Vec<(i64, i64)> = self.rows("SELECT id, length(raw) FROM bodies ORDER BY fetched_at", [], |r| Ok((r.get(0)?, r.get(1)?)));
        for (id, len) in rows {
            if excess <= 0 { break; }
            let _ = self.c.execute("DELETE FROM bodies WHERE id=?", [id]);
            let _ = self.c.execute("UPDATE messages SET has_body=0 WHERE id=?", [id]);
            excess -= len;
        }
        let _ = self.c.execute_batch("PRAGMA incremental_vacuum;");
    }

    // ---------------------------------------------------------------- offline queue

    /// Id of a row just inserted, 0 when that failed (disk full).
    fn inserted(&self, r: rusqlite::Result<usize>) -> i64 {
        match r { Ok(1) => self.c.last_insert_rowid(), _ => 0 }
    }

    /// Queue a change for the server; 0 = it couldn't be saved. `delay` (seconds) leaves room for "Undo".
    pub fn push_op(&self, account: &str, kind: &str, data: serde_json::Value, raw: Option<&[u8]>, delay: i64) -> i64 {
        self.inserted(self.c.execute("INSERT INTO ops(account, kind, data, raw, next_try) VALUES (?,?,?,?,?)",
            params![account, kind, data.to_string(), raw, if delay > 0 { super::util::now() + delay } else { 0 }]))
    }

    pub fn ops(&self, account: &str) -> Vec<Op> {
        self.rows("SELECT id, kind, data, raw, tries FROM ops WHERE account=? AND next_try<=? ORDER BY id", params![account, super::util::now()], |r| Ok(Op { id: r.get(0)?, kind: r.get(1)?,
            data: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(), raw: r.get(3)?, tries: r.get(4)? }))
    }

    pub fn op_done(&self, id: i64) { let _ = self.c.execute("DELETE FROM ops WHERE id=?", [id]); }

    /// Try again later: after 30 s, then twice as long each time, at most 30 s × 2^`max`.
    pub fn op_retry(&self, id: i64, tries: i64, err: &str, max: i64) {
        let wait = 30i64 << tries.min(max);
        let _ = self.c.execute("UPDATE ops SET tries=?, next_try=?, error=? WHERE id=?", params![tries + 1, super::util::now() + wait, err, id]);
    }

    // ---------------------------------------------------------------- outbox

    /// Queue a message for sending; 0 = it couldn't be saved.
    pub fn outbox_add(&self, account: &str, raw: &[u8], rcpts: &[String], subject: &str, reply_to: Option<i64>, draft: Option<(String, u32)>) -> i64 {
        self.inserted(self.c.execute("INSERT INTO outbox(account, raw, rcpts, subject, created, reply_to, draft_folder, draft_uid) VALUES (?,?,?,?,?,?,?,?)",
            params![account, raw, serde_json::to_string(rcpts).unwrap_or_default(), subject, super::util::now(), reply_to,
                draft.as_ref().map(|d| d.0.clone()), draft.as_ref().map(|d| d.1)]))
    }

    fn outbox_query(&self, sql: &str, p: impl rusqlite::Params) -> Vec<OutboxItem> {
        self.rows(sql, p, |r| Ok(OutboxItem { id: r.get(0)?, account: r.get(1)?, raw: r.get(2)?,
            rcpts: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(), subject: r.get(4)?, tries: r.get(5)?,
            error: r.get(6)?, created: r.get(7)?, reply_to: r.get(8)?,
            draft_uid: match (r.get::<_, Option<String>>(9)?, r.get::<_, Option<u32>>(10)?) { (Some(f), Some(u)) => Some((f, u)), _ => None } }))
    }

    pub fn outbox_due(&self) -> Vec<OutboxItem> {
        self.outbox_query("SELECT id, account, raw, rcpts, subject, tries, error, created, reply_to, draft_folder, draft_uid FROM outbox WHERE failed=0 AND next_try<=? ORDER BY id", [super::util::now()])
    }

    pub fn outbox_all(&self) -> Vec<OutboxItem> {
        self.outbox_query("SELECT id, account, raw, rcpts, subject, tries, error, created, reply_to, draft_folder, draft_uid FROM outbox ORDER BY id", [])
    }

    pub fn outbox_count(&self) -> (usize, usize) {
        self.c.query_row("SELECT COUNT(*), IFNULL(SUM(failed),0) FROM outbox", [], |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize))).unwrap_or((0, 0))
    }

    /// False when the row is still there (disk full): it must not be sent again.
    pub fn outbox_done(&self, id: i64) -> bool { self.c.execute("DELETE FROM outbox WHERE id=?", [id]).is_ok() }

    pub fn outbox_has(&self, id: i64) -> bool { self.c.query_row("SELECT 1 FROM outbox WHERE id=?", [id], |_| Ok(())).is_ok() }

    pub fn outbox_retry_later(&self, id: i64, tries: i64, err: &str, permanent: bool) {
        let wait = 30i64 << tries.min(5);
        let _ = self.c.execute("UPDATE outbox SET tries=?, next_try=?, error=?, failed=? WHERE id=?",
            params![tries + 1, super::util::now() + wait, err, permanent, id]);
    }

    /// "Send now" / "Retry": clear the wait and the failed mark.
    pub fn outbox_retry_now(&self, id: Option<i64>) {
        match id {
            Some(id) => { let _ = self.c.execute("UPDATE outbox SET next_try=0, failed=0 WHERE id=?", [id]); }
            None => { let _ = self.c.execute("UPDATE outbox SET next_try=0 WHERE failed=0", []); }
        }
    }

    pub fn outbox_take(&self, id: i64) -> Option<OutboxItem> {
        let v = self.outbox_query("SELECT id, account, raw, rcpts, subject, tries, error, created, reply_to, draft_folder, draft_uid FROM outbox WHERE id=?", [id]).into_iter().next()?;
        self.outbox_done(id).then_some(v)
    }

    // ---------------------------------------------------------------- local drafts (compose state)

    /// None = it couldn't be saved.
    pub fn draft_save(&self, id: i64, json: &str) -> Option<i64> {
        if id > 0 {
            self.c.execute("INSERT OR REPLACE INTO drafts(id, data, updated) VALUES (?,?,?)", params![id, json, super::util::now()]).ok().map(|_| id)
        } else {
            Some(self.inserted(self.c.execute("INSERT INTO drafts(data, updated) VALUES (?,?)", params![json, super::util::now()]))).filter(|&id| id > 0)
        }
    }

    pub fn drafts(&self) -> Vec<(i64, String)> {
        self.rows("SELECT id, data FROM drafts ORDER BY updated DESC", [], |r| Ok((r.get(0)?, r.get(1)?)))
    }

    pub fn draft_delete(&self, id: i64) { let _ = self.c.execute("DELETE FROM drafts WHERE id=?", [id]); }

    // ---------------------------------------------------------------- contacts (autocomplete)

    pub fn bump_contact(&self, addr: &str, name: &str, weight: i64) {
        if addr.is_empty() || !addr.contains('@') { return; }
        let _ = self.c.execute("INSERT INTO contacts(addr, name, score, last) VALUES (lower(?1),?2,?3,?4)
            ON CONFLICT(addr) DO UPDATE SET score=score+?3, last=?4, name=CASE WHEN ?2!='' THEN ?2 ELSE name END",
            params![addr, name, weight, super::util::now()]);
    }

    pub fn suggest(&self, prefix: &str, n: usize) -> Vec<(String, String)> {
        let p = format!("{}%", prefix.to_lowercase().replace('%', ""));
        self.rows("SELECT name, addr FROM contacts WHERE addr LIKE ?1 OR lower(name) LIKE ?1 OR lower(name) LIKE '% ' || ?1 ORDER BY score DESC, last DESC LIMIT ?2", params![p, n as i64], |r| Ok((r.get(0)?, r.get(1)?)))
    }
}

fn damaged(c: rusqlite::ErrorCode) -> bool { matches!(c, rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) }

fn delete_msg_tx(tx: &rusqlite::Transaction, id: i64) {
    let _ = tx.execute("DELETE FROM fts WHERE rowid=?", [id]);
    let _ = tx.execute("DELETE FROM bodies WHERE id=?", [id]);
    let _ = tx.execute("DELETE FROM messages WHERE id=?", [id]);
}

fn delete_folder_tx(tx: &rusqlite::Transaction, id: i64) {
    let _ = tx.execute("DELETE FROM fts WHERE rowid IN (SELECT id FROM messages WHERE folder=?)", [id]);
    let _ = tx.execute("DELETE FROM bodies WHERE id IN (SELECT id FROM messages WHERE folder=?)", [id]);
    let _ = tx.execute("DELETE FROM messages WHERE folder=?", [id]);
    let _ = tx.execute("DELETE FROM folders WHERE id=?", [id]);
}

const SCHEMA: &str = "
PRAGMA journal_mode=WAL;
PRAGMA synchronous=NORMAL;
PRAGMA auto_vacuum=INCREMENTAL;
PRAGMA temp_store=MEMORY;
CREATE TABLE IF NOT EXISTS folders(
  id INTEGER PRIMARY KEY, account TEXT NOT NULL, path TEXT NOT NULL, delim TEXT NOT NULL DEFAULT '/', role TEXT NOT NULL DEFAULT '',
  uidvalidity INTEGER NOT NULL DEFAULT 0, uidnext INTEGER NOT NULL DEFAULT 0, modseq INTEGER NOT NULL DEFAULT 0,
  synced_at INTEGER NOT NULL DEFAULT 0, noselect INTEGER NOT NULL DEFAULT 0, UNIQUE(account, path));
CREATE TABLE IF NOT EXISTS messages(
  id INTEGER PRIMARY KEY, folder INTEGER NOT NULL, uid INTEGER NOT NULL, account TEXT NOT NULL,
  msgid TEXT NOT NULL DEFAULT '', thread TEXT NOT NULL DEFAULT '', subject TEXT NOT NULL DEFAULT '',
  from_name TEXT NOT NULL DEFAULT '', from_addr TEXT NOT NULL DEFAULT '', to_list TEXT NOT NULL DEFAULT '', cc_list TEXT NOT NULL DEFAULT '',
  date INTEGER NOT NULL DEFAULT 0, seen INTEGER NOT NULL DEFAULT 0, flagged INTEGER NOT NULL DEFAULT 0, answered INTEGER NOT NULL DEFAULT 0,
  draft INTEGER NOT NULL DEFAULT 0, attach INTEGER NOT NULL DEFAULT 0, size INTEGER NOT NULL DEFAULT 0, snippet TEXT NOT NULL DEFAULT '',
  has_body INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0, in_reply_to TEXT NOT NULL DEFAULT '', refs TEXT NOT NULL DEFAULT '',
  UNIQUE(folder, uid));
CREATE INDEX IF NOT EXISTS messages_by_date ON messages(folder, date DESC);
CREATE INDEX IF NOT EXISTS messages_by_thread ON messages(account, thread);
CREATE TABLE IF NOT EXISTS bodies(id INTEGER PRIMARY KEY, raw BLOB NOT NULL, fetched_at INTEGER NOT NULL DEFAULT 0);
CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(subject, people, body, tokenize='unicode61 remove_diacritics 2');
CREATE TABLE IF NOT EXISTS ops(id INTEGER PRIMARY KEY, account TEXT NOT NULL, kind TEXT NOT NULL, data TEXT NOT NULL, raw BLOB,
  tries INTEGER NOT NULL DEFAULT 0, next_try INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '');
CREATE TABLE IF NOT EXISTS outbox(id INTEGER PRIMARY KEY, account TEXT NOT NULL, raw BLOB NOT NULL, rcpts TEXT NOT NULL, subject TEXT NOT NULL DEFAULT '',
  created INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0, next_try INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '',
  failed INTEGER NOT NULL DEFAULT 0, reply_to INTEGER, draft_folder TEXT, draft_uid INTEGER);
CREATE TABLE IF NOT EXISTS drafts(id INTEGER PRIMARY KEY, data TEXT NOT NULL, updated INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS contacts(addr TEXT PRIMARY KEY, name TEXT NOT NULL DEFAULT '', score INTEGER NOT NULL DEFAULT 0, last INTEGER NOT NULL DEFAULT 0);
";

#[cfg(test)]
mod tests {
    use super::*;

    fn new_msg(uid: u32, thread: &str, subject: &str, date: i64, seen: bool) -> NewMsg {
        NewMsg { uid, msgid: format!("m{uid}@x"), thread: thread.into(), subject: subject.into(), from_name: "Anna Müller".into(), from_addr: "anna@x.de".into(),
            to: "max@y.de".into(), cc: String::new(), date, flags: if seen { vec!["\\Seen".into()] } else { vec![] }, attach: false, size: 100,
            in_reply_to: String::new(), refs: String::new() }
    }

    #[test]
    fn damaged_file() {
        let d = std::env::temp_dir().join(format!("gm-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("mail.db");
        assert!(!Db::open_or_reset(&p).unwrap().1);
        assert!(!Db::open_or_reset(&p).unwrap().1);
        std::fs::write(&p, vec![b'x'; 9000]).unwrap();
        let (db, reset) = Db::open_or_reset(&p).unwrap();
        assert!(reset && d.join("mail.damaged.db").exists());
        assert_eq!(db.push_op("a", "append", serde_json::json!({}), None, 0), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn waiting_changes() {
        let d = std::env::temp_dir().join(format!("gm-ops-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&d);
        let mut db = Db::open_at(&d).unwrap();
        db.set_folders("a1", &[("INBOX".into(), "/".into(), "inbox".into(), false)]);
        let f = db.folder_by_role("a1", "inbox").unwrap();
        db.insert(f.id, "a1", vec![new_msg(1, "t", "x", 1, true), new_msg(2, "t", "y", 2, true)]);
        db.push_op("a1", "flags", serde_json::json!({"folder": "INBOX", "uids": [1], "add": "\\Seen", "remove": ""}), None, 0);
        // the server still says "unread" for both: only the one without a waiting change follows
        db.update_flags(f.id, &[(1, vec![]), (2, vec![])]);
        assert!(db.msg_by_uid(f.id, 1).unwrap().seen && !db.msg_by_uid(f.id, 2).unwrap().seen);
        db.push_op("a1", "append", serde_json::json!({"folder": "INBOX", "flags": ""}), Some(b"x"), 0);
        db.reset_folder(f.id);
        assert_eq!(db.ops("a1").iter().map(|o| o.kind.as_str()).collect::<Vec<_>>(), ["append"]);
        db.store_body(99, b"raw", "", "", false);
        assert!(db.body(99).is_none());
        let _ = std::fs::remove_file(&d);
    }

    #[test]
    fn cache_roundtrip() {
        let p = std::env::temp_dir().join(format!("gm-test-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut db = Db::open_at(&p).unwrap();
        db.set_folders("a1", &[("INBOX".into(), "/".into(), "inbox".into(), false), ("Sent".into(), "/".into(), "sent".into(), false)]);
        let inbox = db.folder_by_role("a1", "inbox").unwrap();
        let ids = db.insert(inbox.id, "a1", vec![new_msg(1, "t1", "Grüße aus Bad Dürrheim", 100, false), new_msg(2, "t1", "Re: Grüße", 200, true), new_msg(3, "t2", "Rechnung", 150, true)]);
        assert_eq!(ids.len(), 3);
        assert!(db.insert(inbox.id, "a1", vec![new_msg(1, "t1", "dup", 1, false)]).is_empty());
        let list = db.list(Scope::Unified, false, false, 100);
        assert_eq!(list.iter().map(|m| m.uid).collect::<Vec<_>>(), vec![2, 3, 1]);
        assert_eq!(db.counts()[&inbox.id], (1, 3));
        assert_eq!(db.thread("a1", "t1", inbox.id).len(), 2);
        // FTS: prefix + diacritics-insensitive
        assert_eq!(db.search("durrh", None, 10).len(), 1);
        assert_eq!(db.search("gru", None, 10).len(), 2);
        assert_eq!(db.search("rech", Some(inbox.id), 10)[0].uid, 3);
        db.store_body(ids[2].0, b"Subject: x\r\n\r\nInvoice body", "Invoice body", "Invoice body text", false);
        assert_eq!(db.search("invoice", None, 10).len(), 1);
        assert_eq!(db.update_flags(inbox.id, &[(1, vec!["\\Seen".into(), "\\Flagged".into()])]), 1);
        assert_eq!(db.list(Scope::Flagged, false, false, 10).len(), 1);
        assert_eq!(db.delete_uids(inbox.id, &[3]), 1);
        assert!(db.search("invoice", None, 10).is_empty());
        let op = db.push_op("a1", "move", serde_json::json!({"folder": "INBOX", "uids": [1], "dest": "Archive"}), None, 0);
        assert_eq!(db.ops("a1").len(), 1);
        db.op_done(op);
        db.outbox_add("a1", b"raw", &["b@c.de".into()], "Hi", None, None);
        assert_eq!(db.outbox_count(), (1, 0));
        db.bump_contact("Anna@X.de", "Anna Müller", 3);
        assert_eq!(db.suggest("ann", 5)[0].1, "anna@x.de");
        assert_eq!(db.suggest("mül", 5).len(), 1);
        db.set_folders("a1", &[("INBOX".into(), "/".into(), "inbox".into(), false)]);
        assert!(db.folder_by_role("a1", "sent").is_none());
        let _ = std::fs::remove_file(&p);
    }
}
