//! Folder change notifications for the folders on screen, so the view refreshes by itself when
//! another app (or Explorer, or our own file operations) changes them. One sleeping thread waits
//! on the change handles plus a control event: zero CPU while nothing happens.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;

struct Shared { want: Vec<PathBuf>, changed: Vec<PathBuf> }

pub struct Watcher { shared: Arc<Mutex<Shared>>, control: isize, current: Vec<PathBuf> }

impl Watcher {
    pub fn new() -> Watcher {
        let shared = Arc::new(Mutex::new(Shared { want: Vec::new(), changed: Vec::new() }));
        let control = unsafe { CreateEventW(None, false, false, None) }.map(|h| h.0 as isize).unwrap_or(0);
        let s = shared.clone();
        let _ = std::thread::Builder::new().name("watch".into()).stack_size(128 * 1024).spawn(move || run(s, control));
        Watcher { shared, control, current: Vec::new() }
    }

    /// Watch exactly these folders (cheap to call every frame: only acts on a change).
    pub fn set(&mut self, dirs: Vec<PathBuf>) {
        if dirs == self.current { return; }
        self.current = dirs.clone();
        self.shared.lock().unwrap().want = dirs;
        unsafe { let _ = SetEvent(HANDLE(self.control as _)); }
    }

    /// Folders that changed since the last call.
    pub fn take(&self) -> Vec<PathBuf> { std::mem::take(&mut self.shared.lock().unwrap().changed) }
}

fn run(shared: Arc<Mutex<Shared>>, control: isize) {
    crate::power::background_thread();
    let control = HANDLE(control as _);
    let mut watched: Vec<(PathBuf, HANDLE)> = Vec::new();
    loop {
        let want = shared.lock().unwrap().want.clone();
        if want.iter().ne(watched.iter().map(|w| &w.0)) {
            for (_, h) in watched.drain(..) { unsafe { let _ = FindCloseChangeNotification(h); } }
            for d in want {
                let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;
                if let Ok(h) = unsafe { FindFirstChangeNotificationW(&super::long_path(&d), false, filter) } {
                    watched.push((d, h));
                }
            }
        }
        let mut handles: Vec<HANDLE> = vec![control];
        handles.extend(watched.iter().map(|w| w.1));
        let r = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        // (failed: don't spin if it keeps failing)
        if i >= handles.len() { std::thread::sleep(Duration::from_secs(1)); continue; }
        if i == 0 { continue; }
        // coalesce bursts (a copy of 1,000 files fires constantly): report at most ~6x a second
        let mut hit = vec![false; watched.len()];
        let mut dead = vec![false; watched.len()];
        hit[i - 1] = true;
        dead[i - 1] = unsafe { FindNextChangeNotification(watched[i - 1].1) }.is_err();
        let until = std::time::Instant::now() + Duration::from_millis(160);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() { break; }
            let r = unsafe { WaitForMultipleObjects(&handles[1..], false, left.as_millis() as u32) };
            if r == WAIT_TIMEOUT { break; }
            let j = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
            if j >= watched.len() { break; }
            hit[j] = true;
            if dead[j] { break; }
            dead[j] = unsafe { FindNextChangeNotification(watched[j].1) }.is_err();
        }
        let mut s = shared.lock().unwrap();
        for (k, w) in watched.iter().enumerate() { if hit[k] && !s.changed.contains(&w.0) { s.changed.push(w.0.clone()); } }
        drop(s);
        // a folder that was deleted keeps its handle signalled: stop watching it (no busy loop)
        for k in (0..watched.len()).rev() {
            if dead[k] { unsafe { let _ = FindCloseChangeNotification(watched[k].1); } watched.remove(k); }
        }
        crate::wake();
    }
}
