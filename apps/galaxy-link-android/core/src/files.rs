//! File transfers on top of `galaxy_link_proto::transfer`. Sources are file descriptors the Java
//! glue opened from content:// URIs (share sheet, picker); incoming files are MediaStore items in
//! Download/Galaxy Share, kept IS_PENDING until the checksum matches so half files never show up.

use std::fs::File;
use std::os::fd::FromRawFd;
use std::os::unix::fs::FileExt;
use std::time::Instant;

use galaxy_link_proto::transfer::{Incoming, Outgoing};
use linkshared::{TState, Transfer};

pub struct Out {
    pub file: File,
    pub xfer: Outgoing,
    pub state: TState,
    /// Offer sent, waiting for `file_accept`.
    pub offered: bool,
    pub accepted: bool,
    pub error: Option<String>,
    pub rate: Rate,
    /// Already restarted once after a checksum rejection.
    pub retried: bool,
}

pub struct In {
    pub file: File,
    pub xfer: Incoming,
    pub uri: String,
    pub key: String,
    pub mime: String,
    pub state: TState,
    pub error: Option<String>,
    pub rate: Rate,
}

/// Smoothed bytes/s for the UI.
pub struct Rate { last: Instant, last_bytes: u64, pub bps: u64 }

impl Rate {
    pub fn new() -> Rate { Rate { last: Instant::now(), last_bytes: 0, bps: 0 } }
    pub fn update(&mut self, total: u64) {
        let dt = self.last.elapsed().as_secs_f64();
        if dt >= 0.5 {
            let inst = (total.saturating_sub(self.last_bytes)) as f64 / dt;
            self.bps = if self.bps == 0 { inst as u64 } else { (self.bps as f64 * 0.6 + inst * 0.4) as u64 };
            self.last = Instant::now();
            self.last_bytes = total;
        }
    }
}

impl Out {
    /// Takes ownership of `fd`.
    pub fn new(id: &str, fd: i32, name: &str, size: u64, mime: &str) -> Out {
        let file = unsafe { File::from_raw_fd(fd) };
        // Some providers report no size: measure it.
        let size = if size == 0 { file.metadata().map(|m| m.len()).unwrap_or(0) } else { size };
        let mime = if mime.is_empty() { "application/octet-stream" } else { mime };
        Out { file, xfer: Outgoing::new(id, name, size, mime), state: TState::Waiting, offered: false, accepted: false,
              error: None, rate: Rate::new(), retried: false }
    }

    /// Receiver resumes at `offset`: hash the prefix it already has so `file_done` covers the whole file.
    pub fn accept(&mut self, offset: u64) -> Result<(), String> {
        let n = self.xfer.on_accept(offset).map_err(|e| e.to_string())?;
        hash_range(&self.file, n, |b| self.xfer.hash_prefix(b))?;
        self.accepted = true;
        self.state = TState::Active;
        self.rate = Rate::new();
        self.rate.update(offset);
        Ok(())
    }

    /// Next chunk to send as (header msg, bytes), or None when everything was sent.
    pub fn next_chunk(&mut self) -> Result<Option<(galaxy_link_proto::Msg, Vec<u8>)>, String> {
        let Some((off, len)) = self.xfer.next_chunk() else { return Ok(None) };
        let mut buf = vec![0u8; len];
        self.file.read_exact_at(&mut buf, off).map_err(|e| format!("read failed: {e}"))?;
        self.xfer.on_sent(&buf).map_err(|e| e.to_string())?;
        self.rate.update(self.xfer.sent);
        Ok(Some((self.xfer.data_msg(off, len), buf)))
    }

    /// Connection lost: offer again (resuming) after the next connect.
    pub fn requeue(&mut self) {
        if matches!(self.state, TState::Active | TState::Waiting) {
            self.state = TState::Waiting;
            self.offered = false;
            self.accepted = false;
        }
    }

    /// The receiver's checksum didn't match: send the whole file again (once).
    pub fn restart(&mut self) {
        self.retried = true;
        self.xfer = Outgoing::new(&self.xfer.id, &self.xfer.name, self.xfer.size, &self.xfer.mime);
        self.state = TState::Waiting;
        self.offered = false;
        self.accepted = false;
    }

    pub fn view(&self) -> Transfer {
        Transfer {
            id: self.xfer.id.clone(), name: self.xfer.name.clone(), size: self.xfer.size, done: self.xfer.sent,
            incoming: false, state: self.state, rate: if self.state == TState::Active { self.rate.bps } else { 0 },
            uri: None, mime: self.xfer.mime.clone(), error: self.error.clone(), note: None,
        }
    }
}

impl In {
    /// `fd` (owned) is the MediaStore item opened "rw"; `have` = bytes already in it from an earlier try.
    pub fn new(id: &str, name: &str, size: u64, fd: i32, have: u64, uri: String, key: String, mime: &str) -> Result<In, String> {
        let file = unsafe { File::from_raw_fd(fd) };
        let mut xfer = Incoming::new(id, name, size, Some(have));
        let off = xfer.accept_offset();
        if off == 0 {
            file.set_len(0).map_err(|e| e.to_string())?;
        } else {
            hash_range(&file, off, |b| xfer.hash_prefix(b))?;
        }
        let mut rate = Rate::new();
        rate.update(off);
        Ok(In { file, xfer, uri, key, mime: mime.to_string(), state: TState::Active, error: None, rate })
    }

    pub fn data(&mut self, offset: u64, bytes: &[u8]) -> Result<(), String> {
        self.xfer.on_data(offset, bytes).map_err(|e| e.to_string())?;
        self.file.write_all_at(bytes, offset).map_err(|e| format!("write failed: {e}"))?;
        self.rate.update(self.xfer.received);
        Ok(())
    }

    pub fn finish(&mut self, sha: &str) -> Result<(), String> {
        self.xfer.on_done(sha).map_err(|e| e.to_string())?;
        self.file.sync_data().map_err(|e| e.to_string())
    }

    pub fn view(&self) -> Transfer {
        Transfer {
            id: self.xfer.id.clone(), name: self.xfer.name.clone(), size: self.xfer.size, done: self.xfer.received,
            incoming: true, state: self.state, rate: if self.state == TState::Active { self.rate.bps } else { 0 },
            uri: (self.state == TState::Done).then(|| self.uri.clone()), mime: self.mime.clone(), error: self.error.clone(), note: None,
        }
    }
}

/// Feed bytes [0, n) of `f` to `sink` in 1 MiB pieces.
fn hash_range(f: &File, n: u64, mut sink: impl FnMut(&[u8])) -> Result<(), String> {
    let mut buf = vec![0u8; galaxy_link_proto::CHUNK];
    let mut pos = 0u64;
    while pos < n {
        let len = ((n - pos) as usize).min(buf.len());
        f.read_exact_at(&mut buf[..len], pos).map_err(|e| format!("read failed: {e}"))?;
        sink(&buf[..len]);
        pos += len as u64;
    }
    Ok(())
}
