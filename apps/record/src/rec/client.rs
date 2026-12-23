//! The controls' side of a recording: starts `GalaxyRecord.exe --engine <pipe>`, hands it the
//! recording spec and relays its events to the UI thread. The engine is a separate process, so if
//! a graphics driver or encoder crashes, only it goes down; this side reports
//! `Event::Crashed` and the file (fragmented MP4) is kept up to the last finished fragment.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::{HSTRING, PCWSTR, PWSTR};

use super::proto::{self, ToEngine};
use super::{Event, Output, Spec, Stats};
use crate::pipe::Pipe;

#[derive(Default)]
struct State {
    pipe: Option<Arc<Pipe>>,
    /// Commands sent before the engine connected.
    pending: Vec<String>,
    elapsed: f64,
    /// When `elapsed` was true (the engine reports once a second).
    at: Option<std::time::Instant>,
    fps: u32,
    stats: Stats,
    cam_pos: (f32, f32),
}

pub struct Recorder {
    pub spec: Spec,
    st: Arc<Mutex<State>>,
}

/// GalaxyRecord.exe: ourselves when standalone, `..\GalaxyRecord\GalaxyRecord.exe` when hosted.
pub fn engine_exe() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    if me.file_name().is_some_and(|n| n.eq_ignore_ascii_case("GalaxyRecord.exe")) { return Some(me); }
    crate::sys::sibling("GalaxyRecord")
}

impl Recorder {
    /// Start the engine; it reports `Armed` (or `Failed`) and then waits for `go`.
    pub fn arm(spec: Spec, tx: Sender<Event>, notify: (HWND, u32)) -> Recorder {
        static N: AtomicU32 = AtomicU32::new(0);
        let st = Arc::new(Mutex::new(State { fps: spec.fps, cam_pos: spec.cam_pos, ..Default::default() }));
        let (st2, sp) = (st.clone(), spec.clone());
        let (hwnd, msg) = (notify.0.0 as isize, notify.1);
        let _ = std::thread::Builder::new().name("record-client".into()).spawn(move || {
            let send = |e: Event| {
                let _ = tx.send(e);
                unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), msg, WPARAM(0), LPARAM(0)); }
            };
            let name = format!(r"\\.\pipe\GalaxyRecord-{}-{}-{}", crate::pipe::user_sid().unwrap_or_default(), std::process::id(), N.fetch_add(1, Ordering::Relaxed));
            let Some(pipe) = Pipe::server(&name) else { send(Event::Failed("Could not open the connection to the recorder.".into())); return };
            let Some(exe) = engine_exe() else { send(Event::Failed("GalaxyRecord.exe was not found next to the other Cosmos Suite apps.".into())); return };
            let mut cmd: Vec<u16> = format!("\"{}\" --engine {name}", exe.display()).encode_utf16().chain([0]).collect();
            let exe_w = HSTRING::from(exe.as_os_str());
            let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
            let mut pi = PROCESS_INFORMATION::default();
            let started = unsafe {
                CreateProcessW(PCWSTR(exe_w.as_ptr()), Some(PWSTR(cmd.as_mut_ptr())), None, None, false, PROCESS_CREATION_FLAGS(0), None, PCWSTR::null(), &si, &mut pi)
            };
            if started.is_err() { send(Event::Failed("Could not start the recorder.".into())); return; }
            unsafe { let _ = CloseHandle(pi.hThread); }
            if !pipe.accept(pi.hProcess) {
                unsafe { let _ = CloseHandle(pi.hProcess); }
                send(Event::Failed("The recorder did not start.".into()));
                return;
            }
            let pipe = Arc::new(pipe);
            let _ = pipe.write_line(&serde_json::to_string(&ToEngine::Arm { spec: sp.clone() }).unwrap_or_default());
            {
                let mut s = st2.lock().unwrap();
                for l in s.pending.drain(..) { let _ = pipe.write_line(&l); }
                s.pipe = Some(pipe.clone());
            }
            let mut ended = false;
            while let Some(line) = pipe.read_line() {
                let Some(e) = proto::decode(&line) else { continue };
                match &e {
                    Event::Tick { elapsed, fps, stats } => {
                        let mut s = st2.lock().unwrap();
                        s.elapsed = *elapsed;
                        s.at = Some(std::time::Instant::now());
                        s.fps = *fps;
                        s.stats.merge(stats.clone());
                    }
                    Event::Finished { .. } | Event::Cancelled | Event::Failed(_) => ended = true,
                    _ => {}
                }
                send(e);
            }
            st2.lock().unwrap().pipe = None;
            if !ended {
                let secs = st2.lock().unwrap().elapsed;
                let path = match &sp.output { Output::File(p) if p.exists() => Some(p.clone()), _ => None };
                send(Event::Crashed { path, secs });
            }
            unsafe {
                let _ = WaitForSingleObject(pi.hProcess, 5000);
                let _ = CloseHandle(pi.hProcess);
            }
        });
        Recorder { spec, st }
    }

    fn cmd(&self, c: ToEngine) {
        let line = serde_json::to_string(&c).unwrap_or_default();
        let mut s = self.st.lock().unwrap();
        match &s.pipe { Some(p) => { let _ = p.write_line(&line); } None => s.pending.push(line) }
    }

    pub fn go(&self) { self.cmd(ToEngine::Go); }
    pub fn stop(&self) { self.cmd(ToEngine::Stop); }
    pub fn set_pause(&self, on: bool) { self.cmd(ToEngine::Pause { on }); }
    pub fn set_lock_pause(&self, on: bool) { self.cmd(ToEngine::Lock { on }); }
    pub fn set_fps(&self, v: u32) { self.st.lock().unwrap().fps = v; self.cmd(ToEngine::Fps { v }); }
    pub fn fps(&self) -> u32 { self.st.lock().unwrap().fps }
    pub fn set_mic(&self, on: bool) { self.cmd(ToEngine::Mic { on }); }
    pub fn set_cam(&self, on: bool) { self.cmd(ToEngine::Cam { on }); }
    pub fn set_cam_pos(&self, p: (f32, f32)) { self.st.lock().unwrap().cam_pos = p; self.cmd(ToEngine::CamPos { x: p.0, y: p.1 }); }
    pub fn cam_pos(&self) -> (f32, f32) { self.st.lock().unwrap().cam_pos }
    pub fn save_replay(&self) { self.cmd(ToEngine::SaveReplay); }
    pub fn elapsed_secs(&self) -> f64 { self.st.lock().unwrap().elapsed }
    /// The recorded time and the moment it was true.
    pub fn clock(&self) -> (f64, std::time::Instant) { let s = self.st.lock().unwrap(); (s.elapsed, s.at.unwrap_or_else(std::time::Instant::now)) }
    /// Encoded size (known once the engine reported).
    pub fn out(&self) -> (u32, u32) { self.st.lock().unwrap().stats.out }
    pub fn replay_secs(&self) -> f64 { self.st.lock().unwrap().stats.replay_secs }
    /// Measurements since the last call (perf.jsonl).
    pub fn take_stats(&self) -> Stats {
        let mut s = self.st.lock().unwrap();
        let out = s.stats.clone();
        s.stats.frames = 0; s.stats.skipped = 0; s.stats.heartbeats = 0;
        s.stats.latency_ms.clear(); s.stats.write_ms.clear(); s.stats.gpu_ms.clear();
        out
    }
}

impl Drop for Recorder {
    // the engine finishes the file on its own and reports Finished (or exits when the pipe closes)
    fn drop(&mut self) { self.stop(); }
}
