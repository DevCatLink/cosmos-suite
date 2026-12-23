//! Notes in splice.log what the app was busy with when a frame takes longer than 3 seconds, so a
//! freeze can be traced afterwards. The thread behind it sleeps while the app is idle.
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::thread::Thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
#[repr(usize)]
pub enum At { Start, Sound, Export, Picture, OpenVideo, ReadVideo, Window, Dialog, Present, End }
const NAMES: [&str; 10] = ["starting the frame", "sound", "exporting", "drawing the picture", "opening a video", "reading a video",
    "drawing the window", "a file dialog", "showing the frame", "finishing the frame"];

static AT: AtomicUsize = AtomicUsize::new(0);
/// When the current frame began (ms since start + 1); 0 between frames.
static SINCE: AtomicU64 = AtomicU64::new(0);
static ASLEEP: AtomicBool = AtomicBool::new(false);
static WATCHER: OnceLock<Option<Thread>> = OnceLock::new();
static ZERO: OnceLock<Instant> = OnceLock::new();

fn now() -> u64 { ZERO.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1 }

/// What the UI thread is doing now. Returns what it was doing before.
pub fn at(a: At) -> usize { AT.swap(a as usize, SeqCst) }
pub fn back(before: usize) { AT.store(before, SeqCst); }

pub fn frame_begins() {
    at(At::Start);
    SINCE.store(now(), SeqCst);
    let t = WATCHER.get_or_init(|| std::thread::Builder::new().name("watch".into()).spawn(watch).ok().map(|h| h.thread().clone()));
    if ASLEEP.swap(false, SeqCst) && let Some(t) = t { t.unpark(); }
}

pub fn frame_ends() { SINCE.store(0, SeqCst); }

fn watch() {
    let mut told = 0;
    loop {
        // no frame running: sleep until the next one
        if SINCE.load(SeqCst) == 0 {
            ASLEEP.store(true, SeqCst);
            while ASLEEP.load(SeqCst) { std::thread::park(); }
        }
        std::thread::sleep(Duration::from_secs(1));
        let (since, at) = (SINCE.load(SeqCst), AT.load(SeqCst));
        if since != 0 && since != told && now().saturating_sub(since) > 3000 && at != At::Dialog as usize {
            told = since;
            crate::media::log(&format!("{}: not responding for 3 s while {}", env!("CARGO_PKG_VERSION"), NAMES[at.min(NAMES.len() - 1)]));
        }
    }
}
