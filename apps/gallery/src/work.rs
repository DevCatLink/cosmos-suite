//! Worker pools for decoding. Every pool keeps a "wanted" list that the UI replaces each frame
//! (the last job is served first), so scrolling or flicking through photos never builds a backlog.
//! Background pools run under EcoQoS (efficiency cores); the pool for the photo on screen runs at
//! normal priority because the user is waiting for it.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Condvar, Mutex};

use crate::exif;
use crate::media::Grabber;
use galaxy_picker::index::{Kind, THUMB_SHORT};
use galaxy_picker::wic::{self, Bitmap};
use crate::power;

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Jobs have a key; `busy` holds the keys being worked on right now, so the UI doesn't ask twice
/// (a job dropped from the queue before it started can be asked for again).
pub trait Keyed { fn key(&self) -> u64; }

/// Pending jobs and "stop".
type Queue<J> = Arc<(Mutex<(Vec<J>, bool)>, Condvar)>;

pub struct Pool<J, R> { q: Queue<J>, busy: Arc<Mutex<HashSet<u64>>>, pub rx: Receiver<R> }

impl<J: Keyed + Send + 'static, R: Send + 'static> Pool<J, R> {
    /// `make` builds each thread's job runner (so threads can keep private state, e.g. a video reader).
    pub fn new<F>(name: &str, threads: usize, eco: bool, wake: Wake, make: F) -> Self
    where F: Fn() -> Box<dyn FnMut(J) -> Option<R>> + Send + Sync + 'static {
        let q: Queue<J> = Arc::new((Mutex::new((Vec::new(), false)), Condvar::new()));
        let busy: Arc<Mutex<HashSet<u64>>> = Arc::default();
        let (tx, rx) = channel();
        let make = Arc::new(make);
        for i in 0..threads {
            let (q, tx, wake, make, busy) = (q.clone(), tx.clone(), wake.clone(), make.clone(), busy.clone());
            let _ = std::thread::Builder::new().name(format!("{name}-{i}")).spawn(move || {
                if eco { power::background_thread(); }
                unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
                let mut run = make();
                loop {
                    let job = {
                        let (m, cv) = &*q;
                        let mut g = m.lock().unwrap();
                        loop {
                            if g.1 { return; }
                            if let Some(j) = g.0.pop() { busy.lock().unwrap().insert(j.key()); break j; }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let key = job.key();
                    let r = run(job);
                    busy.lock().unwrap().remove(&key);
                    if let Some(r) = r {
                        if tx.send(r).is_err() { return; }
                        wake();
                    }
                }
            });
        }
        Pool { q, busy, rx }
    }

    /// Is a job with this key being worked on right now?
    pub fn busy(&self, key: u64) -> bool { self.busy.lock().unwrap().contains(&key) }

    /// Replace the pending jobs (the last one is the most urgent).
    pub fn want(&self, jobs: Vec<J>) {
        let (m, cv) = &*self.q;
        m.lock().unwrap().0 = jobs;
        cv.notify_all();
    }
}

impl<J, R> Drop for Pool<J, R> {
    fn drop(&mut self) {
        let (m, cv) = &*self.q;
        if let Ok(mut g) = m.lock() { g.1 = true; }
        cv.notify_all();
    }
}

// ---------------------------------------------------------------- grid thumbnails

/// `need_duration`: the index doesn't know the video's length yet (non-MP4 containers).
pub struct ThumbJob { pub id: u32, /** `Item::rev` when asked */ pub rev: u32, pub path: PathBuf, pub kind: Kind, pub thumb: PathBuf, pub cloud: bool, pub need_duration: bool }
impl Keyed for ThumbJob { fn key(&self) -> u64 { self.id as u64 } }
pub struct ThumbDone { pub id: u32, pub rev: u32, pub bmp: Option<Bitmap>, pub duration: Option<f32>, /** decode time (perf log) */ pub ms: f32 }

/// Thumbnails the grid is waiting for right now. The scanner's background detail pass yields while
/// this is above zero, so visible tiles fill first (disk and CPU go to what the user looks at).
pub static THUMBS_WANTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Grid thumbnails are on-demand work (the tiles on screen): normal priority, not EcoQoS.
pub fn thumb_pool(wake: Wake) -> Pool<ThumbJob, ThumbDone> {
    // 2 on the laptop, 4 on the 16-thread desktop (WIC decode + disk; more just queues on the disk)
    Pool::new("thumbs", crate::hw::workers(6), false, wake, || {
        let mut grab: Option<Grabber> = None;
        Box::new(move |j: ThumbJob| {
            let t = std::time::Instant::now();
            let mut d = make_thumb(j, &mut grab);
            d.ms = t.elapsed().as_secs_f32() * 1000.0;
            Some(d)
        })
    })
}

pub fn make_thumb(j: ThumbJob, grab: &mut Option<Grabber>) -> ThumbDone {
    let mut duration = None;
    let mut why: Vec<String> = Vec::new();
    // 1) disk cache
    if j.thumb.exists() {
        match wic::thumbnail_of_file(&j.thumb, THUMB_SHORT) { Err(e) => why.push(format!("cached thumbnail: {}", e.message())), Ok(b) => {
            if j.kind == Kind::Video && j.need_duration && !j.cloud {
                duration = grab.get_or_insert_with(Grabber::new).duration(&j.path).map(|d| d as f32);
            }
            return ThumbDone { id: j.id, rev: j.rev, bmp: Some(b), duration, ms: 0.0 };
        } }
    }
    // 2) decode the original (never for cloud placeholders: reading would download them)
    let made = if j.cloud {
        None
    } else {
        match j.kind {
            Kind::Image => wic::thumbnail_of_file(&j.path, THUMB_SHORT).map_err(|e| why.push(format!("WIC: {} ({:#010x})", e.message(), e.code().0))).ok(),
            Kind::Raw => { let r = raw_image(&j.path, THUMB_SHORT, THUMB_SHORT * 4, false); if r.is_none() { why.push("RAW: no usable preview or codec".into()); } r }
            Kind::Video => match grab.get_or_insert_with(Grabber::new).grab(&j.path, None, THUMB_SHORT) {
                Ok((b, d)) => { duration = Some(d as f32); Some(b) }
                Err(e) => { why.push(format!("video: {e}")); None }
            },
        }
    };
    // 3) Windows' own thumbnail (cloud files, codecs only the shell has)
    let made = made.or_else(|| wic::shell_thumbnail(&j.path, THUMB_SHORT).map_err(|e| why.push(format!("shell: {}", e.message()))).ok());
    match &made {
        Some(b) => if let Err(e) = wic::save_jpeg(&j.thumb, b) { crate::log::line(&format!("thumbnail not cached {}: {}", j.thumb.display(), e.message())); },
        None => crate::log::line(&format!("no thumbnail for {}: {}", j.path.display(), why.join("; "))),
    }
    ThumbDone { id: j.id, rev: j.rev, bmp: made, duration, ms: 0.0 }
}

/// A RAW photo: the embedded JPEG preview (fast) or, if it is too small, the WIC raw codec
/// (Microsoft "Raw Image Extension"). `full` = prefer the codec (full sensor resolution).
/// `short`/`max_long` as in `wic::decode`.
pub fn raw_image(path: &std::path::Path, short: u32, max_long: u32, full: bool) -> Option<Bitmap> {
    let ex = exif::read(path);
    let orient = ex.as_ref().map(|e| e.orientation as u32).filter(|o| (1..=8).contains(o)).unwrap_or(1);
    // embedded JPEGs: from the TIFF tags, plus a marker scan when those are missing or tiny
    let mut cands: Vec<(u64, u64)> = ex.as_ref().map(|e| e.previews.clone()).unwrap_or_default();
    if cands.first().is_none_or(|c| c.1 < 200 * 1024) {
        for c in exif::find_embedded_jpegs(path) { if !cands.contains(&c) { cands.push(c); } }
        cands.sort_by_key(|c| std::cmp::Reverse(c.1));
    }
    let from_preview = |need_long: u32| -> Option<Bitmap> {
        for &c in &cands {
            let Some(bytes) = exif::preview_bytes(path, c) else { continue };
            let Ok(dec) = wic::open_memory(&bytes) else { continue };
            let Ok(fr) = (unsafe { dec.GetFrame(0) }) else { continue };
            let (mut w, mut h) = (0u32, 0u32);
            if unsafe { fr.GetSize(&mut w, &mut h) }.is_err() || w.max(h) < need_long { continue; }
            // the preview may carry its own orientation; otherwise the RAW's applies
            let o = wic::orientation(&fr);
            if let Ok(b) = wic::decode(&fr, short, max_long, if o != 1 { o } else { orient }) { return Some(b); }
        }
        None
    };
    let codec = || {
        let d = wic::open_file(path).ok()?;
        let fr = unsafe { d.GetFrame(0) }.ok()?;
        let o = wic::orientation(&fr);
        wic::decode(&fr, short, max_long, if o != 1 { o } else { orient }).ok()
    };
    if full { return codec().or_else(|| from_preview(0)); }
    let need = max_long.min(short.saturating_mul(3) / 2).min(2048);
    from_preview(need).or_else(codec).or_else(|| from_preview(0))
}

// ---------------------------------------------------------------- viewer images

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Level { Screen, Full }

pub struct ImgJob { pub id: u32, pub rev: u32, pub path: PathBuf, pub kind: Kind, pub level: Level, pub max_long: u32 }
impl Keyed for ImgJob { fn key(&self) -> u64 { img_key(self.id, self.level) } }
pub fn img_key(id: u32, level: Level) -> u64 { (id as u64) << 1 | (level == Level::Full) as u64 }
pub struct ImgDone { pub id: u32, pub rev: u32, pub level: Level, pub bmp: Option<Bitmap> }

pub fn image_pool(name: &str, eco: bool, wake: Wake) -> Pool<ImgJob, ImgDone> {
    Pool::new(name, 1, eco, wake, || Box::new(|j: ImgJob| {
        let bmp = match j.kind {
            Kind::Raw => raw_image(&j.path, u32::MAX, j.max_long, j.level == Level::Full),
            _ => (|| {
                let d = wic::open_file(&j.path).ok()?;
                let fr = unsafe { d.GetFrame(0) }.ok()?;
                let o = wic::orientation(&fr);
                wic::decode(&fr, u32::MAX, j.max_long, o).ok()
            })().or_else(|| wic::shell_thumbnail(&j.path, j.max_long.min(2560)).ok()),
        };
        Some(ImgDone { id: j.id, rev: j.rev, level: j.level, bmp })
    }))
}

// ---------------------------------------------------------------- seek-bar previews

pub struct HoverJob { pub path: PathBuf, pub bucket: u32, pub t: f64 }
impl Keyed for HoverJob { fn key(&self) -> u64 { self.bucket as u64 } }
pub struct HoverDone { pub path: PathBuf, pub bucket: u32, pub bmp: Option<Bitmap> }

pub fn hover_pool(wake: Wake) -> Pool<HoverJob, HoverDone> {
    Pool::new("seekpreview", 1, false, wake, || {
        let mut g = Grabber::new();
        Box::new(move |j: HoverJob| {
            let bmp = g.grab(&j.path, Some(j.t), 180).map(|x| x.0).ok();
            Some(HoverDone { path: j.path, bucket: j.bucket, bmp })
        })
    })
}
