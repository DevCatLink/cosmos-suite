//! Item storage in the state directory (`/var/lib/galaxy-relay/items/<id>.blob` + `<id>.json`).
//! The index lives in memory and is rebuilt from the `.json` files at start; the blob's length
//! on disk is the upload's resume point. Every limit is enforced here.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

use galaxy_relay::api::{InboxItem, Poll, SentItem, SentState, UploadState};
use galaxy_relay::{now_ms, valid_id};
use serde::{Deserialize, Serialize};

use crate::config::Config;

/// Delivered/expired items are remembered (without data) this long so the sender can show it.
const TOMBSTONE_MS: i64 = 3 * 86_400_000;
/// An upload that made no progress for this long is dropped (its quota is freed).
const STALE_UPLOAD_MS: i64 = 24 * 3_600_000;
const MAX_ITEMS_PER_DEVICE: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub from: String,
    pub to: String,
    pub size: u64,
    pub created_ms: i64,
    pub expires_ms: i64,
    pub state: SentState,
    #[serde(default)]
    pub touched_ms: i64,
    #[serde(skip)]
    pub received: u64,
    /// A PUT is writing right now (one writer per item).
    #[serde(skip)]
    pub busy: bool,
}

impl Item {
    fn holds_space(&self) -> bool { matches!(self.state, SentState::Uploading | SentState::Waiting) }
    fn upload_state(&self) -> UploadState {
        UploadState { id: self.id.clone(), size: self.size, received: self.received, complete: self.state != SentState::Uploading, expires_ms: self.expires_ms }
    }
}

#[derive(Debug, PartialEq)]
pub enum StoreError { NotFound, Forbidden, Conflict(String), TooBig, Full(String), Bad(String), Io(String) }

impl From<io::Error> for StoreError { fn from(e: io::Error) -> Self { StoreError::Io(e.to_string()) } }

impl StoreError {
    pub fn status(&self) -> (u16, String) {
        match self {
            StoreError::NotFound => (404, "no such item".into()),
            StoreError::Forbidden => (403, "not your item".into()),
            StoreError::Conflict(m) => (409, m.clone()),
            StoreError::TooBig => (413, "item is larger than the server allows".into()),
            StoreError::Full(m) => (507, m.clone()),
            StoreError::Bad(m) => (400, m.clone()),
            StoreError::Io(m) => (500, format!("storage error: {m}")),
        }
    }
}

struct Inner { items: HashMap<String, Item>, seq: HashMap<String, u64>, base_seq: u64 }

pub struct Store {
    cfg: Config,
    dir: PathBuf,
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Free bytes on the data disk (statvfs; replaceable in tests).
    free: Box<dyn Fn() -> u64 + Send + Sync>,
}

pub fn disk_free(path: &std::path::Path) -> u64 {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap_or_default();
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 { return 0; }
    s.f_bavail as u64 * s.f_frsize as u64
}

impl Store {
    pub fn open(cfg: Config, free: Box<dyn Fn() -> u64 + Send + Sync>) -> io::Result<Store> {
        let dir = cfg.data_dir.join("items");
        fs::create_dir_all(&dir)?;
        let mut items = HashMap::new();
        for e in fs::read_dir(&dir)? {
            let p = e?.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
            if let Some(id) = name.strip_suffix(".json") {
                let it: Option<Item> = fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok());
                match it {
                    Some(mut it) if it.id == id && valid_id(id) => {
                        let blob = dir.join(format!("{id}.blob"));
                        it.received = fs::metadata(&blob).map(|m| m.len()).unwrap_or(0).min(it.size);
                        if it.state == SentState::Waiting && it.received != it.size { it.state = SentState::Expired; } // blob lost
                        items.insert(id.to_string(), it);
                    }
                    _ => { let _ = fs::remove_file(&p); }
                }
            } else if name.ends_with(".tmp") {
                let _ = fs::remove_file(&p);
            }
        }
        // Blobs without an index entry are leftovers: delete.
        for e in fs::read_dir(&dir)? {
            let p = e?.path();
            if let Some(id) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".blob")) {
                if !items.get(id).is_some_and(Item::holds_space) { let _ = fs::remove_file(&p); }
            }
        }
        // Change counters start at "now" so a client's `since` from before a restart is always older.
        let base_seq = now_ms() as u64;
        Ok(Store { cfg, dir, inner: Mutex::new(Inner { items, seq: HashMap::new(), base_seq }), changed: Condvar::new(), free })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> { self.inner.lock().unwrap_or_else(|e| e.into_inner()) }

    fn blob(&self, id: &str) -> PathBuf { self.dir.join(format!("{id}.blob")) }

    fn save(&self, it: &Item) {
        let tmp = self.dir.join(format!("{}.json.tmp", it.id));
        if let Ok(b) = serde_json::to_vec(it) {
            if fs::write(&tmp, b).is_ok() { let _ = fs::rename(&tmp, self.dir.join(format!("{}.json", it.id))); }
        }
    }

    fn bump(inner: &mut Inner, dev: &str) {
        let base = inner.base_seq;
        *inner.seq.entry(dev.to_string()).or_insert(base) += 1;
    }

    pub fn used(&self) -> u64 { self.lock().items.values().filter(|i| i.holds_space()).map(|i| i.size).sum() }

    pub fn accepting(&self) -> bool { (self.free)() >= self.cfg.min_free() }

    /// Reserve space for a new item from `from` to `to` (`to` must be a registered device).
    pub fn create(&self, from: &str, to: &str, size: u64) -> Result<UploadState, StoreError> {
        if size > self.cfg.max_item() { return Err(StoreError::TooBig); }
        if from == to { return Err(StoreError::Bad("can't send to yourself".into())); }
        let mut g = self.lock();
        let used: u64 = g.items.values().filter(|i| i.holds_space()).map(|i| i.size).sum();
        if used + size > self.cfg.quota() {
            return Err(StoreError::Full(format!("relay server storage is full ({} MB of {} MB used)", used >> 20, self.cfg.quota_mb)));
        }
        // Space still to be written by unfinished uploads counts as taken.
        let pending: u64 = g.items.values().filter(|i| i.state == SentState::Uploading).map(|i| i.size - i.received).sum();
        let free = (self.free)();
        if free < self.cfg.min_free() + pending + size {
            return Err(StoreError::Full("the relay server's disk is nearly full".into()));
        }
        if g.items.values().filter(|i| i.from == from && i.holds_space()).count() >= MAX_ITEMS_PER_DEVICE {
            return Err(StoreError::Full("too many items waiting".into()));
        }
        let now = now_ms();
        let it = Item {
            id: galaxy_relay::new_id(), from: from.into(), to: to.into(), size, created_ms: now,
            expires_ms: now + self.cfg.expiry_ms(), state: SentState::Uploading, touched_ms: now, received: 0, busy: false,
        };
        File::create(self.blob(&it.id))?;
        self.save(&it);
        let st = it.upload_state();
        Self::bump(&mut g, from);
        g.items.insert(it.id.clone(), it);
        Ok(st)
    }

    pub fn upload_state(&self, dev: &str, id: &str) -> Result<UploadState, StoreError> {
        let g = self.lock();
        let it = g.items.get(id).ok_or(StoreError::NotFound)?;
        if it.from != dev { return Err(StoreError::Forbidden); }
        if !it.holds_space() { return Err(StoreError::NotFound); }
        Ok(it.upload_state())
    }

    /// Append `len` bytes from `body` at `offset` (must be the current end). Bytes that arrive
    /// before a connection drop are kept: the next attempt resumes after them.
    pub fn put(&self, dev: &str, id: &str, offset: u64, len: u64, body: &mut dyn Read) -> Result<UploadState, StoreError> {
        {
            let mut g = self.lock();
            let it = g.items.get_mut(id).ok_or(StoreError::NotFound)?;
            if it.from != dev { return Err(StoreError::Forbidden); }
            if it.state != SentState::Uploading { return Err(StoreError::Conflict("upload already finished".into())); }
            if it.busy { return Err(StoreError::Conflict("another upload of this item is running".into())); }
            if offset != it.received { return Err(StoreError::Conflict(format!("expected offset {}", it.received))); }
            if offset + len > it.size { return Err(StoreError::Bad("more bytes than announced".into())); }
            it.busy = true;
        }
        let res = (|| -> io::Result<()> {
            let mut f = OpenOptions::new().write(true).open(self.blob(id))?;
            f.set_len(offset)?; // drop any torn tail beyond the accepted end
            use std::io::Seek;
            f.seek(io::SeekFrom::Start(offset))?;
            let mut left = len;
            let mut buf = vec![0u8; 256 * 1024];
            while left > 0 {
                let want = left.min(buf.len() as u64) as usize;
                let n = body.read(&mut buf[..want])?;
                if n == 0 { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "upload interrupted")); }
                f.write_all(&buf[..n])?;
                left -= n as u64;
                let mut g = self.lock();
                if let Some(it) = g.items.get_mut(id) { it.received += n as u64; }
            }
            Ok(())
        })();
        let mut g = self.lock();
        let it = g.items.get_mut(id).ok_or(StoreError::NotFound)?;
        it.busy = false;
        it.touched_ms = now_ms();
        it.received = fs::metadata(self.blob(id)).map(|m| m.len()).unwrap_or(0).min(it.size);
        let st = it.upload_state();
        res?;
        Ok(st)
    }

    /// The sender finished: the item becomes visible to the recipient.
    pub fn done(&self, dev: &str, id: &str) -> Result<UploadState, StoreError> {
        let mut g = self.lock();
        let it = g.items.get_mut(id).ok_or(StoreError::NotFound)?;
        if it.from != dev { return Err(StoreError::Forbidden); }
        match it.state {
            SentState::Waiting => return Ok(it.upload_state()),
            SentState::Uploading => {}
            _ => return Err(StoreError::NotFound),
        }
        if it.received != it.size || it.busy { return Err(StoreError::Conflict(format!("only {} of {} bytes arrived", it.received, it.size))); }
        File::open(self.blob(id))?.sync_all()?;
        it.state = SentState::Waiting;
        it.touched_ms = now_ms();
        let (st, to, it2) = (it.upload_state(), it.to.clone(), it.clone());
        self.save(&it2);
        Self::bump(&mut g, &to);
        Self::bump(&mut g, dev);
        drop(g);
        self.changed.notify_all();
        Ok(st)
    }

    /// Open the sealed bytes for the recipient: (file positioned at `start`, total size).
    pub fn open_data(&self, dev: &str, id: &str, start: u64) -> Result<(File, u64), StoreError> {
        let size = {
            let g = self.lock();
            let it = g.items.get(id).ok_or(StoreError::NotFound)?;
            if it.to != dev { return Err(StoreError::Forbidden); }
            if it.state != SentState::Waiting { return Err(StoreError::NotFound); }
            it.size
        };
        if start > size { return Err(StoreError::Bad("range starts after the end".into())); }
        let mut f = File::open(self.blob(id))?;
        use std::io::Seek;
        f.seek(io::SeekFrom::Start(start))?;
        Ok((f, size))
    }

    /// Recipient: delivered (data deleted). Sender: cancel.
    pub fn delete(&self, dev: &str, id: &str) -> Result<(), StoreError> {
        let mut g = self.lock();
        let it = g.items.get_mut(id).ok_or(StoreError::NotFound)?;
        let new = if it.to == dev && it.state == SentState::Waiting { SentState::Delivered }
                  else if it.from == dev && it.holds_space() { SentState::Expired }
                  else if it.to == dev || it.from == dev { return Ok(()) } // already gone: idempotent
                  else { return Err(StoreError::Forbidden) };
        it.state = new;
        it.touched_ms = now_ms();
        let it2 = it.clone();
        let _ = fs::remove_file(self.blob(id));
        self.save(&it2);
        Self::bump(&mut g, &it2.from);
        Self::bump(&mut g, &it2.to);
        drop(g);
        self.changed.notify_all();
        Ok(())
    }

    fn poll_now(&self, g: &Inner, dev: &str) -> Poll {
        let seq = g.seq.get(dev).copied().unwrap_or(g.base_seq);
        let mut inbox: Vec<InboxItem> = g.items.values().filter(|i| i.to == dev && i.state == SentState::Waiting)
            .map(|i| InboxItem { id: i.id.clone(), from: i.from.clone(), size: i.size, created_ms: i.created_ms, expires_ms: i.expires_ms }).collect();
        inbox.sort_by_key(|i| i.created_ms);
        let mut sent: Vec<SentItem> = g.items.values().filter(|i| i.from == dev)
            .map(|i| SentItem { id: i.id.clone(), to: i.to.clone(), size: i.size, state: i.state, created_ms: i.created_ms, expires_ms: i.expires_ms }).collect();
        sent.sort_by_key(|i| i.created_ms);
        Poll { seq, inbox, sent }
    }

    /// Long-poll: answer as soon as this device's counter moves past `since`, or after `wait`.
    pub fn poll(&self, dev: &str, since: Option<u64>, wait: Duration) -> Poll {
        let deadline = std::time::Instant::now() + wait;
        let mut g = self.lock();
        loop {
            let seq = g.seq.get(dev).copied().unwrap_or(g.base_seq);
            let fresh = since.is_none_or(|s| s != seq);
            let now = std::time::Instant::now();
            if fresh || now >= deadline { return self.poll_now(&g, dev); }
            g = self.changed.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// Drop expired items, stale uploads and old tombstones. Returns how many items were removed.
    pub fn sweep(&self) -> usize {
        let now = now_ms();
        let mut g = self.lock();
        let mut n = 0;
        let mut forget = Vec::new();
        let mut bumps = Vec::new();
        for it in g.items.values_mut() {
            let expire = match it.state {
                SentState::Waiting => now >= it.expires_ms,
                SentState::Uploading => !it.busy && (now >= it.expires_ms || now - it.touched_ms >= STALE_UPLOAD_MS),
                _ => { if now - it.touched_ms >= TOMBSTONE_MS { forget.push(it.id.clone()); } false }
            };
            if expire {
                it.state = SentState::Expired;
                it.touched_ms = now;
                let _ = fs::remove_file(self.dir.join(format!("{}.blob", it.id)));
                bumps.push((it.from.clone(), it.to.clone()));
                let tmp = self.dir.join(format!("{}.json.tmp", it.id));
                if let Ok(b) = serde_json::to_vec(&*it) { if fs::write(&tmp, b).is_ok() { let _ = fs::rename(&tmp, self.dir.join(format!("{}.json", it.id))); } }
                n += 1;
            }
        }
        for id in forget { g.items.remove(&id); let _ = fs::remove_file(self.dir.join(format!("{id}.json"))); }
        for (a, b) in bumps { Self::bump(&mut g, &a); Self::bump(&mut g, &b); }
        drop(g);
        if n > 0 { self.changed.notify_all(); }
        n
    }

    /// Remove everything that involves devices no longer in the devices file.
    pub fn forget_devices(&self, known: &dyn Fn(&str) -> bool) {
        let ids: Vec<String> = self.lock().items.values().filter(|i| i.holds_space() && (!known(&i.from) || !known(&i.to))).map(|i| i.id.clone()).collect();
        for id in ids {
            let mut g = self.lock();
            if let Some(it) = g.items.get_mut(&id) {
                it.state = SentState::Expired;
                it.touched_ms = now_ms();
                let it2 = it.clone();
                let _ = fs::remove_file(self.blob(&id));
                self.save(&it2);
            }
        }
    }

    #[cfg(test)]
    pub fn age(&self, id: &str, by_ms: i64) {
        let mut g = self.lock();
        if let Some(it) = g.items.get_mut(id) { it.expires_ms -= by_ms; it.touched_ms -= by_ms; }
    }
}
