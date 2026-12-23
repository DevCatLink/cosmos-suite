//! Lazy thumbnails for images, RAW photos, videos and PDFs — only for tiles on screen (plus a
//! little look-ahead). Sources, fastest first: Cosmos Gallery's thumbnail cache (shared suite
//! cache, see SUITE.md), then Windows' own thumbnail cache / extractors (IShellItemImageFactory),
//! which also remembers results across runs. Network files only use thumbnails Windows already has.
//! EcoQoS workers (two on the laptop, one per 4 logical processors on bigger PCs); the UI replaces the wanted list every frame, so fast scrolling never builds
//! a backlog. Bounded texture cache (LRU).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::wic;

pub const SIZE: u32 = 256;
const CAP: usize = 700;
/// `CAP` scaled by RAM (unchanged on the 8 GB laptop).
fn cap() -> usize { CAP * crate::hw::ram_scale() }

pub struct Job { pub key: u64, pub path: PathBuf, pub network: bool }

/// The number: the frame it was last drawn in.
enum Slot { Pending, Ready(egui::TextureHandle, u64), Failed(u64) }

/// What the workers share: jobs waiting, and the ones being decoded or on their way back (not
/// asked for a second time meanwhile).
#[derive(Default)]
struct Queue { jobs: Vec<Job>, running: HashSet<u64> }

pub struct Thumbs {
    q: Arc<(Mutex<Queue>, Condvar)>,
    rx: Receiver<(u64, Option<wic::Bitmap>)>,
    slots: HashMap<u64, Slot>,
    frame: u64,
    /// This frame's requests: visible tiles in drawing order, and look-ahead rows.
    want: Vec<Job>,
    ahead: Vec<Job>,
}

/// Cache key of a file version (path + size + time).
pub fn key(path: &Path, size: u64, mtime: u64) -> u64 { gallery_key(path, size, crate::fs::ft_to_unix(mtime)) }

/// Cosmos Gallery's key: FNV-1a over the case-folded path, size and mtime (unix seconds).
fn gallery_key(path: &Path, size: u64, mtime: i64) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |b: u8| { h ^= b as u64; h = h.wrapping_mul(0x100_0000_01b3); };
    for c in path.to_string_lossy().chars().flat_map(char::to_lowercase) {
        let mut buf = [0u8; 4];
        for b in c.encode_utf8(&mut buf).bytes() { eat(b); }
    }
    for b in size.to_le_bytes() { eat(b); }
    for b in mtime.to_le_bytes() { eat(b); }
    h
}

fn gallery_thumb(k: u64) -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default()
        .join("GalaxyStudio").join("Gallery").join("thumbs").join(format!("{:02x}", k >> 56)).join(format!("{k:016x}.jpg"))
}

impl Thumbs {
    pub fn new() -> Thumbs {
        let q: Arc<(Mutex<Queue>, Condvar)> = Default::default();
        let (tx, rx) = channel();
        for i in 0..crate::hw::workers(6) {
            let (q, tx): (_, Sender<_>) = (q.clone(), tx.clone());
            let _ = std::thread::Builder::new().name(format!("thumbs-{i}")).spawn(move || {
                crate::power::background_thread();
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                loop {
                    let job = {
                        let (m, cv) = &*q;
                        let mut g = m.lock().unwrap();
                        loop {
                            if let Some(j) = g.jobs.pop() { g.running.insert(j.key); break j; }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let gal = gallery_thumb(job.key);
                    let bmp = (gal.exists().then(|| wic::thumbnail_of_file(&gal, SIZE).ok()).flatten())
                        .or_else(|| wic::shell_thumbnail(&job.path, SIZE, job.network).ok());
                    if tx.send((job.key, bmp)).is_err() { return; }
                    crate::wake();
                }
            });
        }
        Thumbs { q, rx, slots: HashMap::new(), frame: 0, want: Vec::new(), ahead: Vec::new() }
    }

    /// Upload finished thumbnails. Call before drawing.
    pub fn poll(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        for (k, bmp) in self.rx.try_iter() {
            let slot = match bmp {
                Some(b) => {
                    let img = egui::ColorImage::from_rgba_premultiplied([b.w as usize, b.h as usize], &b.to_rgba());
                    Slot::Ready(ctx.load_texture(format!("thumb{k:x}"), img, egui::TextureOptions::LINEAR), self.frame)
                }
                None => Slot::Failed(self.frame),
            };
            self.slots.insert(k, slot);
            self.q.0.lock().unwrap().running.remove(&k);
        }
        if self.slots.len() > cap() { self.evict(); }
    }

    /// Hand the workers this frame's wanted list. Call after drawing.
    pub fn submit(&mut self) {
        // workers pop from the end: look-ahead first in the list, the top-left visible tile last
        let mut want = std::mem::take(&mut self.ahead);
        want.extend(std::mem::take(&mut self.want).into_iter().rev());
        let (m, cv) = &*self.q;
        let mut g = m.lock().unwrap();
        want.retain(|j| !g.running.contains(&j.key));
        g.jobs = want;
        if !g.jobs.is_empty() { cv.notify_all(); }
    }

    /// The pictures are gone with the graphics device.
    pub fn forget(&mut self) { self.slots.clear(); }

    fn evict(&mut self) {
        self.slots.retain(|_, s| !matches!(s, Slot::Pending));
        // the oldest go first, files without a picture too; never what was just on screen, or it
        // would be decoded again and again
        let mut ages: Vec<(u64, u64)> = self.slots.iter().filter_map(|(k, s)| match s { Slot::Ready(_, f) | Slot::Failed(f) if *f + 1 < self.frame => Some((*f, *k)), _ => None }).collect();
        ages.sort_unstable();
        for (_, k) in ages.iter().take(self.slots.len().saturating_sub(cap() * 3 / 4)) { self.slots.remove(k); }
    }

    /// Texture for a visible tile, asking for it when missing (tiles drawn first are served first).
    pub fn get(&mut self, job: Job) -> Option<(egui::TextureId, egui::Vec2)> {
        match self.slots.get_mut(&job.key) {
            Some(Slot::Ready(t, f)) => { *f = self.frame; Some((t.id(), t.resolution_vec2())) }
            Some(Slot::Failed(f)) => { *f = self.frame; None }
            Some(Slot::Pending) => { self.want.push(job); None }
            None => { self.slots.insert(job.key, Slot::Pending); self.want.push(job); None }
        }
    }

    /// Prefetch (rows just outside the viewport); never evicts anything.
    pub fn prefetch(&mut self, job: Job) {
        self.slots.entry(job.key).or_insert(Slot::Pending);
        if matches!(self.slots.get(&job.key), Some(Slot::Pending)) { self.ahead.push(job); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// One drawn frame must be enough: with an idle window there may be no second one.
    #[test]
    fn one_frame_starts_the_work() {
        let mut t = Thumbs::new();
        let job = || Job { key: 7, path: PathBuf::from(r"C:\no such picture.jpg"), network: false };
        assert!(t.get(job()).is_none());
        t.submit();
        let (k, bmp) = t.rx.recv_timeout(std::time::Duration::from_secs(20)).expect("a worker took the job");
        assert!(k == 7 && bmp.is_none());
        // on its way back: drawing again doesn't start it twice
        assert!(t.get(job()).is_none());
        t.submit();
        assert!(t.rx.recv_timeout(std::time::Duration::from_millis(500)).is_err());
    }
}
