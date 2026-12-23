//! Picker thumbnail loader: one low-priority (EcoQoS) worker thread. Newest requests first; the
//! queue is replaced by what is visible every frame, so scrolling never builds a backlog.
//! Order: cached thumbnail JPEG → WIC decode of the image (then cached) → Windows shell thumbnail.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

use super::index::{Kind, THUMB_SHORT};
use super::wic::{self, Bitmap};

pub struct Job { pub id: usize, pub path: PathBuf, pub kind: Kind, pub thumb: PathBuf, /** online-only: its bytes are never read, that would download it */ pub cloud: bool }

/// Pending jobs and "stop".
type Queue = Arc<(Mutex<(Vec<Job>, bool)>, Condvar)>;
type Done = (usize, Option<egui::ColorImage>);

pub struct Loader {
    queue: Queue,
    pub results: Receiver<Done>,
}

impl Loader {
    pub fn new(ctx: egui::Context) -> Self {
        let queue: Queue = Arc::new((Mutex::new((Vec::new(), false)), Condvar::new()));
        let (tx, results) = channel();
        let q = queue.clone();
        let _ = std::thread::Builder::new().name("picker-thumbs".into()).spawn(move || worker(q, tx, ctx));
        Loader { queue, results }
    }

    /// Replace the pending requests (most important last).
    pub fn want(&self, jobs: Vec<Job>) {
        let (m, cv) = &*self.queue;
        let mut g = m.lock().unwrap();
        g.0 = jobs;
        cv.notify_one();
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        let (m, cv) = &*self.queue;
        m.lock().unwrap().1 = true;
        cv.notify_one();
    }
}

fn eco() {
    use windows::Win32::System::Threading::*;
    unsafe {
        let s = THREAD_POWER_THROTTLING_STATE { Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED, StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED };
        let _ = SetThreadInformation(GetCurrentThread(), ThreadPowerThrottling, &s as *const _ as _, std::mem::size_of_val(&s) as u32);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

fn worker(q: Queue, tx: Sender<Done>, ctx: egui::Context) {
    eco();
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    loop {
        let job = {
            let (m, cv) = &*q;
            let mut g = m.lock().unwrap();
            loop {
                if g.1 { return; }
                if let Some(j) = g.0.pop() { break j; }
                g = cv.wait(g).unwrap();
            }
        };
        let img = load(&job).map(|b| egui::ColorImage::from_rgba_premultiplied([b.w as usize, b.h as usize], &b.to_rgba()));
        if tx.send((job.id, img)).is_err() { return; }
        ctx.request_repaint();
    }
}

pub fn load(job: &Job) -> Option<Bitmap> {
    // the index can be older than OneDrive's last clean-up, so ask the file itself as well
    let cloud = job.cloud || std::fs::metadata(&job.path).is_ok_and(|m| super::index::is_cloud(&m));
    if !job.thumb.as_os_str().is_empty() && job.thumb.exists() {
        if let Ok(b) = wic::thumbnail_of_file(&job.thumb, THUMB_SHORT) { return Some(b); }
    }
    let made = match job.kind {
        Kind::Image if !cloud => wic::thumbnail_of_file(&job.path, THUMB_SHORT).ok(),
        _ => None,
    }.or_else(|| wic::shell_thumbnail(&job.path, THUMB_SHORT).ok())?;
    // not for online-only files: without a connection Windows may only have a file icon for them, and
    // Cosmos Gallery shares this folder of thumbnails
    if !cloud && !job.thumb.as_os_str().is_empty() { let _ = wic::save_jpeg(&job.thumb, &made); }
    Some(made)
}
