//! Persistent outbox + inbox, shared by the laptop host and the phone core.
//!
//! State lives in `<dir>/queue.json` (small, rewritten after every 4 MiB chunk at most) plus
//! `<dir>/spool/` (sealed copies, phone only) and `<dir>/in/` (partial downloads, plaintext,
//! private app data). Everything resumes after a crash, a reboot or a lost connection:
//! * upload: the server's `received` count is the resume point; sealed bytes are regenerated
//!   from the stored [`SealState`] (or read from the spool file);
//! * download: chunks that were decrypted and written are counted; the next attempt asks the
//!   server for the rest with `Range`.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::api::{InboxItem, SentState};
use crate::client::{Client, Error};
use crate::crypto::{Keypair, Meta, Opener, SealState, Sealer};
use crate::{b64, now_ms, unb64, CHUNK};

/// Another of the user's devices, known from Cosmos Link pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    /// Relay device id.
    pub id: String,
    pub name: String,
    /// X25519 public key (base64url).
    pub pk: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutState {
    /// Not on the server yet (waiting for a network / allowed network).
    Queued,
    Uploading,
    /// On the relay server; delivered when the other device is online.
    Waiting,
    Delivered,
    Failed,
    Cancelled,
}

impl OutState { pub fn finished(self) -> bool { matches!(self, OutState::Delivered | OutState::Failed | OutState::Cancelled) } }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutItem {
    pub local_id: String,
    pub to: String,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub mime: String,
    /// Plaintext file (laptop) or sealed spool copy (`spooled`, phone).
    pub source: PathBuf,
    pub spooled: bool,
    /// Present for plaintext sources: regenerates the sealed bytes at any offset.
    pub seal: Option<SealState>,
    pub total: u64,
    pub server_id: Option<String>,
    pub sent: u64,
    pub state: OutState,
    pub error: Option<String>,
    pub created_ms: i64,
    /// Modification time of `source` when it was queued (laptop).
    #[serde(default)]
    pub source_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InItem {
    pub server_id: String,
    pub from: String,
    pub total: u64,
    /// Sealed prefix (base64url), kept once opened so a resumed download can continue decrypting.
    pub prefix: Option<String>,
    pub name: Option<String>,
    pub plain_size: u64,
    pub chunks_done: u64,
    pub part: PathBuf,
    /// Decrypted and handed to the app; only the server delete is missing.
    pub delivered: bool,
    pub error: Option<String>,
    #[serde(default)]
    pub tries: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Queue {
    outs: Vec<OutItem>,
    ins: Vec<InItem>,
    seq: Option<u64>,
    /// Cancelled while the server wasn't reachable: delete there on the next pass.
    #[serde(default)]
    deletes: Vec<String>,
}

/// What the app shows / does.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Out { local_id: String, name: String, done: u64, total: u64, state: OutState, error: Option<String> },
    In { server_id: String, name: String, done: u64, total: u64 },
    /// A file arrived and was handed to [`Deliver`] (`at` = where it ended up).
    Received { server_id: String, name: String, at: String, from: String, size: u64 },
    InFailed { server_id: String, error: String },
}

/// The app puts a finished download where the user expects it.
pub trait Deliver {
    /// `part` holds the decrypted file; move or copy it and return where it ended up.
    fn deliver(&mut self, part: &Path, meta: &Meta, from: &Peer) -> io::Result<String>;
}

pub struct SyncOpts {
    /// Download items addressed to us (false on metered networks unless the user asked).
    pub download: bool,
    /// Upload queued items (false when the network isn't allowed for uploads).
    pub upload: bool,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Report {
    /// Items waiting for us that we didn't download (metered), and their size.
    pub skipped: usize,
    pub skipped_bytes: u64,
    pub uploaded: usize,
    pub received: usize,
    pub seq: Option<u64>,
}

pub struct Relay {
    dir: PathBuf,
    q: Queue,
    pub me: String,
    pub keys: Keypair,
    pub peers: Vec<Peer>,
    /// Set from any thread to stop a running sync after the current chunk.
    pub stop: Arc<AtomicBool>,
}

fn io_err(m: impl Into<String>) -> io::Error { io::Error::other(m.into()) }

/// A file name that is safe on Windows and Android (no path parts, reserved names or odd characters).
pub fn safe_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    let mut s: String = base.chars().map(|c| if c.is_control() || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4);
    if s.is_empty() || s == "." || s == ".." { s = "file".into(); }
    if reserved { s = format!("_{s}"); }
    // Windows counts UTF-16 units (an emoji is two) and allows 255
    if s.encode_utf16().count() > 180 {
        let ext: String = s.rsplit_once('.').map(|(_, e)| e.chars().take(12).collect()).unwrap_or_default();
        let mut units = 0;
        let stem: String = s.chars().take_while(|c| { units += c.len_utf16(); units <= 150 }).collect();
        s = stem + if ext.is_empty() { "" } else { "." } + &ext;
    }
    s
}

impl Relay {
    pub fn open(dir: &Path, me: String, keys: Keypair, peers: Vec<Peer>) -> io::Result<Relay> {
        fs::create_dir_all(dir.join("spool"))?;
        fs::create_dir_all(dir.join("in"))?;
        let q: Queue = crate::read_state(&dir.join("queue.json"));
        Ok(Relay { dir: dir.to_path_buf(), q, me, keys, peers, stop: Arc::new(AtomicBool::new(false)) })
    }

    fn save(&self) {
        if let Ok(b) = serde_json::to_vec(&self.q) { let _ = crate::write_state(&self.dir.join("queue.json"), &b); }
    }

    pub fn outs(&self) -> &[OutItem] { &self.q.outs }
    pub fn ins(&self) -> &[InItem] { &self.q.ins }
    pub fn seq(&self) -> Option<u64> { self.q.seq }

    /// Something to upload right now?
    pub fn has_uploads(&self) -> bool { self.q.outs.iter().any(|o| matches!(o.state, OutState::Queued | OutState::Uploading)) }
    /// Sent and waiting for the other device (worth polling for "delivered").
    pub fn has_waiting(&self) -> bool { self.q.outs.iter().any(|o| o.state == OutState::Waiting) }

    fn peer(&self, id: &str) -> io::Result<&Peer> { self.peers.iter().find(|p| p.id == id).ok_or_else(|| io_err("that device isn't paired for the relay server")) }

    fn meta(name: &str, size: u64, mime: &str) -> Meta {
        Meta { name: safe_name(name), size, mime: if mime.is_empty() { "application/octet-stream".into() } else { mime.into() }, created_ms: now_ms() }
    }

    fn push(&mut self, o: OutItem) -> String {
        let id = o.local_id.clone();
        self.q.outs.push(o);
        // keep the list bounded: forget the oldest finished entries
        while self.q.outs.len() > 60 {
            match self.q.outs.iter().position(|o| o.state.finished()) { Some(i) => { self.q.outs.remove(i); } None => break }
        }
        self.save();
        id
    }

    /// Queue a file that stays where it is (laptop). Sealed on the fly while uploading.
    pub fn queue_file(&mut self, path: &Path, to: &str, mime: &str) -> io::Result<String> {
        let size = fs::metadata(path)?.len();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_string();
        let peer = self.peer(to)?.clone();
        let sealer = Sealer::new(&self.me, &self.keys, &peer.id, &peer.pk, &Self::meta(&name, size, mime))?;
        let o = OutItem {
            local_id: crate::new_id(), to: to.into(), name: safe_name(&name), size, mime: mime.into(), source: path.to_path_buf(),
            spooled: false, total: sealer.total_len(), seal: Some(sealer.state()), server_id: None, sent: 0,
            state: OutState::Queued, error: None, created_ms: now_ms(), source_ms: modified_ms(path),
        };
        Ok(self.push(o))
    }

    /// Seal `src` into a private spool file first (phone: the content:// grant doesn't outlive the
    /// share sheet, so the upload must not depend on it). `size` must be exact.
    pub fn queue_spooled(&mut self, src: &mut dyn Read, name: &str, size: u64, mime: &str, to: &str) -> io::Result<String> {
        let peer = self.peer(to)?.clone();
        let sealer = Sealer::new(&self.me, &self.keys, &peer.id, &peer.pk, &Self::meta(name, size, mime))?;
        let local_id = crate::new_id();
        let path = self.dir.join("spool").join(format!("{local_id}.sealed"));
        let res = (|| -> io::Result<()> {
            let mut f = io::BufWriter::new(File::create(&path)?);
            f.write_all(&sealer.bytes_at(0, |_, _| Ok(()))?)?;
            let mut buf = vec![0u8; CHUNK];
            let mut k = 0u64;
            let mut left = size;
            loop {
                let n = left.min(CHUNK as u64) as usize;
                src.read_exact(&mut buf[..n]).map_err(|e| io_err(format!("couldn't read the file: {e}")))?;
                f.write_all(&sealer.seal_chunk(k, &buf[..n])?)?;
                left -= n as u64;
                k += 1;
                if left == 0 { break; }
            }
            f.flush()?;
            f.get_ref().sync_all()
        })();
        if let Err(e) = res { let _ = fs::remove_file(&path); return Err(e); }
        let o = OutItem {
            local_id, to: to.into(), name: safe_name(name), size, mime: mime.into(), source: path, spooled: true, seal: None,
            total: sealer.total_len(), server_id: None, sent: 0, state: OutState::Queued, error: None, created_ms: now_ms(), source_ms: None,
        };
        Ok(self.push(o))
    }

    /// Cancel an outgoing item. The server's copy is deleted now or, when that fails, on the next pass.
    pub fn cancel(&mut self, client: Option<&mut Client>, local_id: &str) {
        let Some(o) = self.q.outs.iter_mut().find(|o| o.local_id == local_id) else { return };
        if o.state.finished() { return; }
        if let Some(sid) = o.server_id.clone() {
            if !client.is_some_and(|c| deleted(c, &sid)) { self.q.deletes.push(sid); }
        }
        o.state = OutState::Cancelled;
        if o.spooled { let _ = fs::remove_file(&o.source); }
        self.save();
    }

    /// Forget finished entries (the UI's "Clear").
    pub fn clear_finished(&mut self) {
        self.q.outs.retain(|o| !o.state.finished());
        self.save();
    }

    /// One pass: uploads, then state of sent items + inbox, then downloads.
    pub fn sync(&mut self, client: &mut Client, opts: &SyncOpts, deliver: &mut dyn Deliver, ev: &mut dyn FnMut(Event)) -> Result<Report, Error> {
        let mut rep = Report::default();
        if !self.q.deletes.is_empty() {
            self.q.deletes.retain(|sid| !deleted(client, sid));
            self.save();
        }
        if opts.upload {
            for i in 0..self.q.outs.len() {
                if self.stop.load(Ordering::Relaxed) { break; }
                if !matches!(self.q.outs[i].state, OutState::Queued | OutState::Uploading) { continue; }
                match self.upload(client, i, ev) {
                    Ok(()) => rep.uploaded += 1,
                    Err(Error::Api(code, msg)) if (code < 500 && !matches!(code, 401 | 409 | 429)) || code == 507 => {
                        // permanent for this item (too big, recipient unknown, storage full)
                        let o = &mut self.q.outs[i];
                        o.state = OutState::Failed;
                        o.error = Some(msg);
                        if o.spooled { let _ = fs::remove_file(&o.source); }
                        self.save();
                        ev(out_event(&self.q.outs[i]));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        let poll = client.poll(None, 0)?;
        self.apply_sent(&poll.sent, ev);
        self.q.seq = Some(poll.seq);
        rep.seq = Some(poll.seq);
        self.track_inbox(&poll.inbox);
        for item in poll.inbox {
            if self.stop.load(Ordering::Relaxed) { break; }
            if !opts.download && !self.q.ins.iter().any(|i| i.server_id == item.id && i.delivered) {
                rep.skipped += 1;
                rep.skipped_bytes += item.size;
                continue;
            }
            match self.download(client, &item.id, deliver, ev) {
                Ok(true) => rep.received += 1,
                Ok(false) => {}
                Err(e @ Error::Net(_)) => { self.save(); return Err(e); }
                Err(e) => { ev(Event::InFailed { server_id: item.id.clone(), error: e.to_string() }); }
            }
        }
        self.save();
        Ok(rep)
    }

    /// Long-poll until something changes for this device (or `wait_s` passes). Returns true if
    /// there is anything to fetch or report, so the caller runs [`Relay::sync`].
    pub fn wait_changes(&mut self, client: &mut Client, wait_s: u64) -> Result<bool, Error> {
        let since = self.q.seq;
        let p = client.poll(since, wait_s)?;
        let changed = since != Some(p.seq);
        Ok(changed || !p.inbox.is_empty() && p.inbox.iter().any(|i| !self.q.ins.iter().any(|x| x.server_id == i.id && x.error.is_some())))
    }

    fn apply_sent(&mut self, sent: &[crate::api::SentItem], ev: &mut dyn FnMut(Event)) {
        let mut changed = false;
        for o in self.q.outs.iter_mut().filter(|o| o.state == OutState::Waiting) {
            let Some(sid) = &o.server_id else { continue };
            let new = match sent.iter().find(|s| &s.id == sid).map(|s| s.state) {
                Some(SentState::Delivered) => Some((OutState::Delivered, None)),
                Some(SentState::Expired) => Some((OutState::Failed, Some("Not picked up in time".to_string()))),
                None => Some((OutState::Failed, Some("No longer on the relay server".to_string()))),
                _ => None,
            };
            if let Some((s, e)) = new { o.state = s; o.error = e; changed = true; ev(out_event(o)); }
        }
        if changed { self.save(); }
    }

    /// Drop partial downloads whose item vanished from the server (expired / cancelled by the sender).
    fn track_inbox(&mut self, inbox: &[InboxItem]) {
        let before = self.q.ins.len();
        self.q.ins.retain(|i| {
            let keep = inbox.iter().any(|x| x.id == i.server_id);
            if !keep { let _ = fs::remove_file(&i.part); }
            keep
        });
        for x in inbox {
            if !self.q.ins.iter().any(|i| i.server_id == x.id) {
                self.q.ins.push(InItem {
                    server_id: x.id.clone(), from: x.from.clone(), total: x.size, prefix: None, name: None, plain_size: 0,
                    chunks_done: 0, part: self.dir.join("in").join(format!("{}.part", x.id)), delivered: false, error: None, tries: 0,
                });
            }
        }
        if self.q.ins.len() != before { self.save(); }
    }

    fn upload(&mut self, client: &mut Client, i: usize, ev: &mut dyn FnMut(Event)) -> Result<(), Error> {
        let mut o = self.q.outs[i].clone();
        let changed = o.source_ms.is_some() && modified_ms(&o.source) != o.source_ms;
        if changed && o.sent == 0 && !o.spooled && fs::metadata(&o.source).is_ok_and(|m| m.len() == o.size) {
            // Changed since it was queued, same size: the old key may already have sealed the old
            // content, so the new content gets a new key and a new item.
            let peer = self.peer(&o.to).map_err(|e| Error::Api(403, e.to_string()))?.clone();
            let sealer = Sealer::new(&self.me, &self.keys, &peer.id, &peer.pk, &Self::meta(&o.name, o.size, &o.mime)).map_err(|e| Error::Api(400, e.to_string()))?;
            if let Some(sid) = o.server_id.take() { self.q.deletes.push(sid); }
            o.source_ms = modified_ms(&o.source);
            o.total = sealer.total_len();
            o.seal = Some(sealer.state());
            self.q.outs[i] = o.clone();
            self.save();
        }
        let sealer = match &o.seal { Some(s) => Some(Sealer::from_state(s).map_err(|e| Error::Api(400, e.to_string()))?), None => None };
        // The plaintext must not have changed since it was queued (the seal covers its size).
        if !o.spooled && fs::metadata(&o.source).map(|m| m.len()).ok() != Some(o.size) {
            return Err(Error::Api(400, "The file was changed or moved before it could be sent".into()));
        }
        if o.sent > 0 && changed {
            return Err(Error::Api(400, "The file was changed while it was being sent".into()));
        }
        let mut src = File::open(&o.source).map_err(|e| Error::Api(400, format!("Can't read the file: {e}")))?;
        let (sid, mut offset) = match &o.server_id {
            None => {
                let st = client.create(&o.to, o.total)?;
                self.q.outs[i].server_id = Some(st.id.clone());
                self.save();
                (st.id, 0)
            }
            Some(sid) => match client.upload_state(sid) {
                Ok(st) if st.complete => { self.finish_upload(i, ev); return Ok(()); }
                Ok(st) => (sid.clone(), st.received),
                Err(Error::Api(404, _)) => {
                    // expired on the server while we were offline: start over
                    self.q.outs[i].server_id = None;
                    self.q.outs[i].sent = 0;
                    self.save();
                    return self.upload(client, i, ev);
                }
                Err(e) => return Err(e),
            },
        };
        self.q.outs[i].state = OutState::Uploading;
        ev(out_event(&self.q.outs[i]));
        let mut last_save = std::time::Instant::now();
        while offset < o.total {
            if self.stop.load(Ordering::Relaxed) { self.save(); return Err(Error::Net("stopped".into())); }
            let bytes = match &sealer {
                Some(s) => s.bytes_at(offset, |off, buf| { read_at(&mut src, off, buf) })?,
                None => {
                    let n = (o.total - offset).min((CHUNK + 16) as u64) as usize;
                    let mut b = vec![0u8; n];
                    read_at(&mut src, offset, &mut b)?;
                    b
                }
            };
            let st = client.put(&sid, offset, &bytes)?;
            offset = st.received;
            let x = &mut self.q.outs[i];
            x.sent = offset;
            ev(out_event(x));
            if last_save.elapsed().as_secs() >= 2 { self.save(); last_save = std::time::Instant::now(); }
        }
        client.done(&sid)?;
        self.finish_upload(i, ev);
        Ok(())
    }

    fn finish_upload(&mut self, i: usize, ev: &mut dyn FnMut(Event)) {
        let o = &mut self.q.outs[i];
        o.sent = o.total;
        o.state = OutState::Waiting;
        o.error = None;
        if o.spooled { let _ = fs::remove_file(&o.source); }
        ev(out_event(o));
        self.save();
    }

    /// Ok(true) = received now.
    fn download(&mut self, client: &mut Client, sid: &str, deliver: &mut dyn Deliver, ev: &mut dyn FnMut(Event)) -> Result<bool, Error> {
        let idx = self.q.ins.iter().position(|i| i.server_id == sid).ok_or_else(|| Error::Api(404, "gone".into()))?;
        if self.q.ins[idx].tries >= 5 && self.q.ins[idx].error.is_some() { return Ok(false); }
        if self.q.ins[idx].delivered {
            client.delete(sid)?;
            self.q.ins.remove(idx);
            self.save();
            return Ok(false);
        }
        let from = self.peer(&self.q.ins[idx].from).map_err(|e| Error::Api(403, e.to_string()))?.clone();
        let res = self.fetch(client, idx, &from, ev);
        let it = &mut self.q.ins[idx];
        let opener = match res {
            Ok(o) => o,
            Err(Error::Api(0, m)) => {
                // decryption/format error: the item can never be opened; remove it
                it.tries += 1;
                it.error = Some(m.clone());
                let _ = fs::remove_file(&it.part);
                if it.tries >= 3 { let _ = client.delete(sid); }
                self.save();
                return Err(Error::Api(422, m));
            }
            Err(e) => { self.save(); return Err(e); }
        };
        let part = self.q.ins[idx].part.clone();
        let at = deliver.deliver(&part, &opener.meta, &from).map_err(|e| Error::Api(500, format!("couldn't save the file: {e}")))?;
        self.q.ins[idx].delivered = true;
        self.save();
        let _ = fs::remove_file(&part);
        ev(Event::Received { server_id: sid.to_string(), name: opener.meta.name.clone(), at, from: from.name.clone(), size: opener.meta.size });
        client.delete(sid)?;
        self.q.ins.retain(|i| i.server_id != sid);
        self.save();
        Ok(true)
    }

    /// Download + decrypt into the part file (one request from the resume point). Error code 0 =
    /// the item itself is bad (not sealed for us by this peer, or damaged).
    fn fetch(&mut self, client: &mut Client, idx: usize, from: &Peer, ev: &mut dyn FnMut(Event)) -> Result<Opener, Error> {
        let bad = |e: io::Error| Error::Api(0, e.to_string());
        let (me, keys) = (self.me.clone(), self.keys.clone());
        let (from_id, from_pk) = (from.id.clone(), from.pk.clone());
        let lookup = move |id: &str| (id == from_id).then(|| from_pk.clone());
        // the partial file must hold everything we counted (it may have been cleaned up): else start over
        {
            let it = &mut self.q.ins[idx];
            let want = (it.chunks_done * CHUNK as u64).min(it.plain_size);
            if it.prefix.is_some() && fs::metadata(&it.part).map(|m| m.len()).ok().is_none_or(|n| n < want) {
                it.prefix = None;
                it.chunks_done = 0;
            }
        }
        let it = self.q.ins[idx].clone();
        let mut opener = match it.prefix.as_deref().and_then(unb64) {
            Some(p) => Some(Opener::open(&p, &me, &keys, &lookup).map_err(bad)?),
            None => None,
        };
        if let Some(o) = &opener { if it.chunks_done >= o.chunks() { return Ok(opener.unwrap()); } }
        let mut k = if opener.is_some() { it.chunks_done } else { 0 };
        let start = opener.as_ref().map(|o| o.chunk_range(k).0).unwrap_or(0);
        let mut part = match &opener {
            Some(_) => {
                let mut f = OpenOptions::new().write(true).open(&it.part).map_err(|e| Error::Api(500, e.to_string()))?;
                f.set_len(k * CHUNK as u64).map_err(|e| Error::Api(500, e.to_string()))?;
                use std::io::Seek;
                f.seek(io::SeekFrom::End(0)).map_err(|e| Error::Api(500, e.to_string()))?;
                Some(f)
            }
            None => None,
        };
        let mut head: Vec<u8> = Vec::new();
        let mut new_prefix: Option<Vec<u8>> = None;
        let mut pending: Vec<u8> = Vec::with_capacity(CHUNK + 16);
        let mut fail: Option<Error> = None;
        let stop = self.stop.clone();
        let total = it.total;
        let part_path = it.part.clone();
        let sid = it.server_id.clone();
        let r = client.download(&it.server_id, start, &mut |mut b: &[u8]| {
            if opener.is_none() {
                head.extend_from_slice(b);
                let n = match Opener::prefix_needed(&head) {
                    Ok(Some(n)) if head.len() >= n => n,
                    Ok(_) if head.len() > 64 * 1024 => { fail = Some(Error::Api(0, "bad item".into())); return Err(io_err("bad item")); }
                    Ok(_) => return Ok(()),
                    Err(e) => { fail = Some(Error::Api(0, e.to_string())); return Err(e); }
                };
                let o = Opener::open(&head[..n], &me, &keys, &lookup).map_err(|e| { fail = Some(Error::Api(0, e.to_string())); e })?;
                if o.total_len() != total { fail = Some(Error::Api(0, "item size doesn't match".into())); return Err(io_err("size")); }
                part = Some(File::create(&part_path)?);
                new_prefix = Some(head[..n].to_vec());
                pending.extend_from_slice(&head[n..]);
                opener = Some(o);
                b = &[];
            }
            let o = opener.as_ref().unwrap();
            let f = part.as_mut().unwrap();
            loop {
                if k >= o.chunks() { if b.is_empty() && pending.is_empty() { return Ok(()); } return Err(io_err("item is longer than announced")); }
                let want = o.chunk_range(k).1;
                let take = (want - pending.len().min(want)).min(b.len());
                pending.extend_from_slice(&b[..take]);
                b = &b[take..];
                if pending.len() < want { return Ok(()); }
                let pt = o.open_chunk(k, &pending[..want]).map_err(|e| { fail = Some(Error::Api(0, e.to_string())); e })?;
                f.write_all(&pt)?;
                pending.drain(..want);
                k += 1;
                ev(Event::In { server_id: sid.clone(), name: o.meta.name.clone(), done: (k * CHUNK as u64).min(o.meta.size), total: o.meta.size });
                if stop.load(Ordering::Relaxed) { return Err(io::Error::new(io::ErrorKind::Interrupted, "stopped")); }
            }
        });
        if let Some(f) = &part { let _ = f.sync_data(); }
        let x = &mut self.q.ins[idx];
        if let Some(p) = new_prefix { x.prefix = Some(b64(&p)); }
        if let Some(o) = &opener { x.name = Some(o.meta.name.clone()); x.plain_size = o.meta.size; }
        x.chunks_done = k;
        self.save();
        if let Some(f) = fail { return Err(f); }
        let o = opener.ok_or_else(|| Error::Net("download interrupted".into()))?;
        r?;
        if k < o.chunks() { return Err(Error::Net("download interrupted".into())); }
        Ok(o)
    }
}

fn modified_ms(p: &Path) -> Option<u64> {
    let t = fs::metadata(p).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Delete an item on the server. False = not reachable, try again later.
fn deleted(client: &mut Client, sid: &str) -> bool {
    match client.delete(sid) { Err(Error::Net(_)) => false, Err(Error::Api(c, _)) => c < 500 && c != 401, _ => true }
}

fn read_at(f: &mut File, off: u64, buf: &mut [u8]) -> io::Result<()> {
    use std::io::Seek;
    f.seek(io::SeekFrom::Start(off))?;
    f.read_exact(buf)
}

fn out_event(o: &OutItem) -> Event {
    Event::Out { local_id: o.local_id.clone(), name: o.name.clone(), done: o.sent, total: o.total, state: o.state, error: o.error.clone() }
}

/// Unique path in `dir` for `name` ("a.jpg", "a (2).jpg", …).
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let name = safe_name(name);
    let p = dir.join(&name);
    if !p.exists() { return p; }
    let (stem, ext) = match name.rsplit_once('.') { Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")), _ => (name.clone(), String::new()) };
    for n in 2..10_000 {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() { return p; }
    }
    dir.join(format!("{stem} ({}){ext}", crate::new_id()))
}

/// Deliver into a folder (the laptop's Downloads\Galaxy Share).
pub struct ToFolder(pub PathBuf);

impl Deliver for ToFolder {
    fn deliver(&mut self, part: &Path, meta: &Meta, _from: &Peer) -> io::Result<String> {
        fs::create_dir_all(&self.0)?;
        let dst = unique_path(&self.0, &meta.name);
        if fs::rename(part, &dst).is_err() {
            fs::copy(part, &dst)?;
            let _ = fs::remove_file(part);
        }
        Ok(dst.to_string_lossy().into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Windows\\a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name(" .. "), "file");
        assert_eq!(safe_name("photo.jpg. "), "photo.jpg");
        assert!(safe_name(&"x".repeat(400)).chars().count() <= 180);
        let long = safe_name(&format!("{}.jpg", "😀".repeat(170)));
        assert!(long.encode_utf16().count() <= 180 && long.ends_with(".jpg"));
        let d = std::env::temp_dir().join(format!("gr-names-{}", crate::new_id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.jpg"), b"1").unwrap();
        assert_eq!(unique_path(&d, "a.jpg"), d.join("a (2).jpg"));
        let _ = fs::remove_dir_all(&d);
    }
}
