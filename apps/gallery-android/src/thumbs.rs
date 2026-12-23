//! Thumbnails (MediaStore's own cached thumbnails, fetched on 2 worker threads, visible cells first)
//! and full-size images for the viewer (1 worker). Textures live in a bounded LRU; idle = no work.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Instant;

use egui::{ColorImage, TextureHandle, TextureOptions};
use galaxykit::jvm;
use serde_json::json;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Req { pub id: i64, /** `Item::version` */ pub version: u64, pub video: bool, pub size: u32 }

struct Done { req: Req, w: u32, h: u32, rgba: Vec<u8>, ms: u32 }

#[derive(Default)]
struct Queue { wanted: VecDeque<Req>, /** being decoded, or decoded and not uploaded yet */ inflight: HashSet<i64> }

struct Shared { q: Mutex<Queue>, cv: Condvar, done: Mutex<Vec<Done>>, op: &'static str }

impl Shared {
    fn worker(self: Arc<Self>) {
        loop {
            let req = {
                let mut q = self.q.lock().unwrap();
                loop {
                    if let Some(r) = q.wanted.pop_front() {
                        if q.inflight.insert(r.id) { break r; }
                    } else {
                        q = self.cv.wait(q).unwrap(); // idle: blocked, no CPU
                    }
                }
            };
            let t = Instant::now();
            let arg = if self.op == "thumb" { json!({ "id": req.id, "video": req.video, "size": req.size }) }
                      else { json!({ "id": req.id, "video": req.video, "max": req.size }) };
            let bytes = jvm::ui_bytes(self.op, arg);
            let ms = t.elapsed().as_millis() as u32;
            // unreadable (cloud-only, corrupt): remembered as 0 × 0 so we don't retry every frame
            let (w, h, rgba) = bytes.and_then(picture).unwrap_or_default();
            self.done.lock().unwrap().push(Done { req, w, h, rgba, ms });
            jvm::repaint();
        }
    }
}

/// [w u32 LE][h u32 LE][RGBA8888] from Java, checked.
fn picture(b: Vec<u8>) -> Option<(u32, u32, Vec<u8>)> {
    let n = |i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let (w, h) = (n(0)?, n(4)?);
    (w > 0 && h > 0 && w as usize * h as usize * 4 + 8 == b.len()).then_some((w, h, b))
}

/// `tex` None = can't be read; `size` = the size that was asked for.
pub struct Tex { pub tex: Option<TextureHandle>, pub w: u32, pub h: u32, pub size: u32, version: u64, used: u64 }

pub struct Cache {
    shared: Arc<Shared>,
    map: HashMap<i64, Tex>,
    bytes: usize,
    budget: usize,
    frame: u64,
    per_frame: usize,
    mipmaps: bool,
    pub loaded: u64,
    pub total_ms: u64,
}

impl Cache {
    /// `op`: "thumb" or "decode"; `budget`: texture bytes kept.
    pub fn new(op: &'static str, workers: usize, budget: usize, per_frame: usize) -> Cache {
        let shared = Arc::new(Shared { q: Mutex::new(Queue::default()), cv: Condvar::new(), done: Mutex::new(Vec::new()), op });
        for i in 0..workers {
            let s = shared.clone();
            std::thread::Builder::new().name(format!("{op}{i}")).spawn(move || s.worker()).ok();
        }
        Cache { shared, map: HashMap::new(), bytes: 0, budget, frame: 0, per_frame, mipmaps: op == "decode", loaded: 0, total_ms: 0 }
    }

    /// The texture for `id` if loaded at least `min_size` (else what we have, and it's requested).
    pub fn get(&mut self, id: i64) -> Option<&Tex> {
        let f = self.frame;
        self.map.get_mut(&id).map(|t| { t.used = f; &*t })
    }

    pub fn has_at_least(&self, id: i64, size: u32) -> bool { self.map.get(&id).is_some_and(|t| t.size >= size || t.tex.is_none()) }

    /// Replace the wish list (most important first). Workers pick from the front.
    pub fn want(&mut self, reqs: Vec<Req>) {
        // what is wished for counts as used: if it could be evicted it would be decoded again and again
        for r in &reqs { if let Some(t) = self.map.get_mut(&r.id) { t.used = self.frame; } }
        let mut q = self.shared.q.lock().unwrap();
        q.wanted = reqs.into_iter().filter(|r| !self.map.get(&r.id).is_some_and(|t| t.size >= r.size || t.tex.is_none())).collect();
        if !q.wanted.is_empty() { self.shared.cv.notify_all(); }
    }

    /// Upload finished decodes (a few per frame keeps scrolling smooth) and evict old textures.
    pub fn pump(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        let ready: Vec<Done> = {
            let mut d = self.shared.done.lock().unwrap();
            let n = d.len().min(self.per_frame);
            d.drain(..n).collect()
        };
        if self.shared.done.lock().unwrap().len() > 0 { ctx.request_repaint(); }
        for d in ready {
            self.shared.q.lock().unwrap().inflight.remove(&d.req.id);
            self.loaded += 1;
            self.total_ms += d.ms as u64;
            let tex = (d.w > 0).then(|| {
                let img = ColorImage::from_rgba_premultiplied([d.w as usize, d.h as usize], &d.rgba[8..]);
                let opts = if self.mipmaps { TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..TextureOptions::LINEAR } } else { TextureOptions::LINEAR };
                ctx.load_texture(format!("m{}", d.req.id), img, opts)
            });
            if d.w == 0 {
                // the bigger picture didn't work out (memory): stay with the one we have
                if let Some(t) = self.map.get_mut(&d.req.id).filter(|t| t.version == d.req.version && t.tex.is_some()) { t.size = t.size.max(d.req.size); continue; }
            }
            if let Some(old) = self.map.remove(&d.req.id) { self.bytes -= (old.w * old.h * 4) as usize; }
            self.bytes += (d.w * d.h * 4) as usize;
            self.map.insert(d.req.id, Tex { tex, w: d.w, h: d.h, size: d.req.size, version: d.req.version, used: self.frame });
        }
        if self.bytes > self.budget {
            let mut v: Vec<(u64, i64)> = self.map.iter().map(|(k, t)| (t.used, *k)).collect();
            v.sort_unstable();
            for (used, k) in v {
                if self.bytes <= self.budget * 3 / 4 || used + 2 >= self.frame { break; }
                if let Some(t) = self.map.remove(&k) { self.bytes -= (t.w * t.h * 4) as usize; }
            }
        }
    }

    /// After a library reload (`alive`: id → version): forget what was deleted or edited, and try again
    /// what couldn't be read (it may have been half copied).
    pub fn keep(&mut self, alive: &HashMap<i64, u64>) {
        let gone: Vec<i64> = self.map.iter().filter(|(k, t)| t.tex.is_none() || alive.get(k) != Some(&t.version)).map(|(k, _)| *k).collect();
        for k in gone { if let Some(t) = self.map.remove(&k) { self.bytes -= (t.w * t.h * 4) as usize; } }
    }

    pub fn mb(&self) -> f64 { self.bytes as f64 / 1_048_576.0 }
    pub fn count(&self) -> usize { self.map.len() }
    pub fn avg_ms(&self) -> u64 { self.total_ms.checked_div(self.loaded).unwrap_or(0) }
}
