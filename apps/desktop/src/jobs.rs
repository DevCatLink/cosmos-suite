//! Background work and how its results reach the UI thread.
//!
//! Workers are plain threads under EcoQoS (efficiency cores, low clocks) with COM initialised
//! (MTA). Results are queued as [`Update`]s and the desktop thread is woken with one posted
//! message, however many results arrive — no polling anywhere.

use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{Sender, channel};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::textures::Image;

/// Posted to the hub window when updates are queued.
pub const WM_DATA: u32 = WM_APP + 1;

pub enum Update {
    Weather(Result<crate::widgets::weather::Data, String>),
    Places(Result<Vec<crate::widgets::weather::Place>, String>),
    Photo { id: u32, img: Option<Image>, path: Option<PathBuf> },
    Media(crate::widgets::media::State),
    MediaArt(Option<Image>),
    Recent(Vec<crate::widgets::recent::Item>),
    /// Search widget `id`: the answer to its search number `seq`.
    Search { id: u32, seq: u32, r: Result<Vec<crate::widgets::search::Hit>, String> },
    Brightness(Option<u8>),
    Radios(crate::widgets::toggles::Radios),
    Link(crate::link::Event),
    /// A shell or app icon (grid items, launcher, recent files).
    Icon { key: String, img: Option<Image> },
    Perf(&'static str, f32),
    /// Newest files of the Downloads widget's folder.
    Downloads(u64, std::path::PathBuf, Vec<crate::widgets::downloads::Item>),
    /// One ping round: the router's answer (None = no router known) and the internet's, in ms.
    Ping { router: Option<Option<u32>>, net: Option<u32> },
}

static HUB: AtomicIsize = AtomicIsize::new(0);
static POSTED: AtomicBool = AtomicBool::new(false);
static QUEUE: Mutex<Vec<Update>> = Mutex::new(Vec::new());

pub fn set_hub(h: HWND) {
    HUB.store(h.0 as isize, Ordering::SeqCst);
    // what arrived before there was a window to tell
    POSTED.store(false, Ordering::SeqCst);
    if !QUEUE.lock().unwrap().is_empty() { wake(); }
}

/// Queue a result for the desktop thread.
pub fn send(u: Update) {
    QUEUE.lock().unwrap().push(u);
    wake();
}

pub fn wake() {
    if !POSTED.swap(true, Ordering::AcqRel) {
        let h = HUB.load(Ordering::Relaxed);
        let ok = h != 0 && unsafe { PostMessageW(Some(HWND(h as _)), WM_DATA, WPARAM(0), LPARAM(0)) }.is_ok();
        // not posted (no window yet, or its queue is full): the next one tries again
        if !ok { POSTED.store(false, Ordering::Release); }
    }
}

/// Everything queued since the last call.
pub fn take() -> Vec<Update> {
    // (a swap, not a store: what was set before a wake() that found POSTED true is visible after it)
    POSTED.swap(false, Ordering::AcqRel);
    std::mem::take(&mut *QUEUE.lock().unwrap())
}

type Job = Box<dyn FnOnce() + Send>;

/// A named EcoQoS worker thread running jobs in order.
pub struct Worker { tx: Sender<Job> }

impl Worker {
    pub fn new(name: &str, sta: bool) -> Self {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new().name(name.into()).spawn(move || {
            crate::power::eco_thread();
            use windows::Win32::System::Com::*;
            unsafe { let _ = CoInitializeEx(None, if sta { COINIT_APARTMENTTHREADED } else { COINIT_MULTITHREADED }); }
            while let Ok(j) = rx.recv() { j(); }
        }).ok();
        Worker { tx }
    }

    pub fn run(&self, f: impl FnOnce() + Send + 'static) { let _ = self.tx.send(Box::new(f)); }
}
