//! Hosting the Cosmos Record controls inside another app (Cosmos Taskbar), see HOSTING.md.
//!
//! `start(hooks)` runs the controls on one UI thread of their own (raw Win32 windows drawn with
//! D3D11 + DirectComposition; no winit, so they never touch the host's event loop) and returns a
//! `RecordHandle`. The heavy recording engine runs in a separate GalaxyRecord.exe process only
//! while recording or while instant replay is on.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows::core::w;

pub use crate::config::TargetMode;

pub type OnToast = Box<dyn Fn(&ToastInfo) -> bool + Send + Sync>;
pub type Anchor = Box<dyn Fn() -> Option<(i32, i32)> + Send + Sync>;

/// How the host plugs in. All callbacks may be called from the controls' UI thread; keep them cheap
/// (e.g. PostMessage to your own window).
#[derive(Default)]
pub struct HostHooks {
    /// Running inside another app: no tray icon, no "start with Windows" of our own, and a
    /// standalone GalaxyRecord.exe that is already running is asked to hand over.
    pub hosted: bool,
    /// Command line to apply at start (standalone: the process arguments).
    pub args: Vec<String>,
    /// The state changed (phase, recorded time once a second, replay on/off): read `state()`.
    pub on_change: Option<Box<dyn Fn() + Send + Sync>>,
    /// Show a message yourself; return true if you did (our card is skipped).
    pub on_toast: Option<OnToast>,
    /// Bottom-right corner (physical pixels) for our cards, e.g. just above the taskbar's tray.
    pub popup_anchor: Option<Anchor>,
}

/// A message the host may render instead of our card.
#[derive(Clone, Debug)]
pub enum ToastInfo {
    Info { title: String, text: String },
    /// A recording, replay or screenshot was saved (`note`: a warning, e.g. it stopped unexpectedly).
    Saved { path: PathBuf, video: bool, secs: f64, bytes: u64, note: Option<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Phase { #[default] Idle, Countdown(u32), Recording, Paused, Stopping }

#[derive(Clone, Debug, Default)]
pub struct RecordState {
    pub phase: Phase,
    /// Recorded time (pauses excluded).
    pub elapsed_secs: f64,
    /// Quality preset of the running recording ("Balanced"…).
    pub preset: Option<String>,
    pub replay_on: bool,
    pub last_saved: Option<PathBuf>,
    /// The last recording's problem in plain words ("Recording stopped unexpectedly. The file was
    /// saved up to 1:23."), cleared by the next successful one.
    pub problem: Option<String>,
}

#[derive(Debug)]
pub(crate) enum HostCmd { Start(Option<TargetMode>), Stop, Pause(bool), Screenshot(TargetMode), SaveReplay, Toolbar, Settings, Args(Vec<String>), Quit }

struct Inner {
    hooks: HostHooks,
    state: Mutex<RecordState>,
    cmds: Mutex<VecDeque<HostCmd>>,
    hwnd: AtomicIsize,
    ready: (Mutex<Option<bool>>, Condvar),
}

/// The controls' view of the host (lives on the UI thread).
pub(crate) struct Host { pub hosted: bool, inner: Arc<Inner> }

impl Host {
    fn new(hooks: HostHooks) -> (Host, Arc<Inner>) {
        let hosted = hooks.hosted;
        let inner = Arc::new(Inner { hooks, state: Mutex::default(), cmds: Mutex::default(), hwnd: AtomicIsize::new(0), ready: Default::default() });
        (Host { hosted, inner: inner.clone() }, inner)
    }
    /// The UI thread is up (Some(main window)) or gone (None).
    pub fn started(&self, hwnd: Option<isize>) {
        self.inner.hwnd.store(hwnd.unwrap_or(0), Ordering::SeqCst);
        let (m, c) = &self.inner.ready;
        *m.lock().unwrap() = Some(hwnd.is_some());
        c.notify_all();
    }
    pub fn take_cmds(&self) -> Vec<HostCmd> { self.inner.cmds.lock().unwrap().drain(..).collect() }
    pub fn push(&self, c: HostCmd) { push(&self.inner, c); }
    pub fn toast(&self, t: &ToastInfo) -> bool { self.inner.hooks.on_toast.as_ref().is_some_and(|f| f(t)) }
    pub fn anchor(&self) -> Option<(i32, i32)> { self.inner.hooks.popup_anchor.as_ref().and_then(|f| f()) }
    pub fn publish(&self, phase: Phase, elapsed_secs: f64, preset: Option<String>, replay_on: bool) {
        {
            let mut s = self.inner.state.lock().unwrap();
            s.phase = phase;
            s.elapsed_secs = elapsed_secs;
            s.preset = preset;
            s.replay_on = replay_on;
        }
        if let Some(f) = &self.inner.hooks.on_change { f(); }
    }
    pub fn set_problem(&self, p: Option<String>) { self.inner.state.lock().unwrap().problem = p; }
    pub fn set_saved(&self, p: PathBuf) { self.inner.state.lock().unwrap().last_saved = Some(p); }
}

fn push(inner: &Inner, c: HostCmd) {
    inner.cmds.lock().unwrap().push_back(c);
    let h = inner.hwnd.load(Ordering::SeqCst);
    if h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as _)), crate::app::WM_HOST, WPARAM(0), LPARAM(0)); } }
}

/// Owns the single-instance mutex (`Local\GalaxyStudio.Record`): whoever holds it gets
/// GalaxyRecord.exe's arguments (`--live-action` from the Now Bar, `--start` …).
struct InstanceMutex(isize);

impl InstanceMutex {
    fn take() -> Option<InstanceMutex> {
        unsafe {
            let h = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Record")).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS { let _ = CloseHandle(h); return None; }
            Some(InstanceMutex(h.0 as isize))
        }
    }
}

impl Drop for InstanceMutex {
    fn drop(&mut self) { unsafe { let _ = CloseHandle(HANDLE(self.0 as _)); } }
}

/// The running controls, for the host.
pub struct RecordHandle {
    inner: Arc<Inner>,
    thread: Option<JoinHandle<()>>,
    _mutex: InstanceMutex,
}

impl RecordHandle {
    /// Start recording: `None` = what the shortcut records (Settings), `Some(Region|Window)`
    /// opens the picker first.
    pub fn start(&self, mode: Option<TargetMode>) { push(&self.inner, HostCmd::Start(mode)); }
    /// Stop and save (also cancels a countdown).
    pub fn stop(&self) { push(&self.inner, HostCmd::Stop); }
    pub fn pause(&self, on: bool) { push(&self.inner, HostCmd::Pause(on)); }
    /// Screenshot: `Screen` saves right away, `Region`/`Window` open the picker.
    pub fn screenshot(&self, mode: TargetMode) { push(&self.inner, HostCmd::Screenshot(mode)); }
    pub fn save_replay(&self) { push(&self.inner, HostCmd::SaveReplay); }
    /// The floating toolbar (the taskbar's "Screen recorder" button).
    pub fn show_toolbar(&self) { push(&self.inner, HostCmd::Toolbar); }
    pub fn open_settings(&self) { push(&self.inner, HostCmd::Settings); }
    /// GalaxyRecord.exe-style arguments (`--start --region`, `--live-action <id> stop` …).
    pub fn handle_args(&self, args: &[String]) { push(&self.inner, HostCmd::Args(args.to_vec())); }
    pub fn state(&self) -> RecordState { self.inner.state.lock().unwrap().clone() }
    /// Close the controls (a running recording keeps going in its engine and is finished there).
    pub fn shutdown(mut self) {
        push(&self.inner, HostCmd::Quit);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// Start the controls on their own UI thread (hosted use). Fails if they could not start, or if a
/// standalone GalaxyRecord.exe is busy recording (it hands over when it stops; try again later).
pub fn start(mut hooks: HostHooks) -> Result<RecordHandle, String> {
    let mutex = match InstanceMutex::take() {
        Some(m) => m,
        None => {
            // a standalone GalaxyRecord.exe is running: ask it to hand over (immediately when idle)
            crate::app::forward(&["--exit-for-host".to_string()]);
            let until = Instant::now() + Duration::from_secs(4);
            loop {
                if let Some(m) = InstanceMutex::take() { break m; }
                if Instant::now() > until { return Err("Cosmos Record is recording right now; it hands over when that recording ends.".into()); }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    };
    let args = std::mem::take(&mut hooks.args);
    let (host, inner) = Host::new(hooks);
    let thread = std::thread::Builder::new().name("galaxy-record-ui".into())
        .spawn(move || crate::app::run_ui(host, args, Instant::now()))
        .map_err(|e| e.to_string())?;
    let (m, c) = &inner.ready;
    let ok = c.wait_timeout_while(m.lock().unwrap(), Duration::from_secs(10), |r| r.is_none()).map(|(g, _)| *g == Some(true)).unwrap_or(false);
    if !ok { return Err("The Cosmos Record controls could not start.".into()); }
    Ok(RecordHandle { inner, thread: Some(thread), _mutex: mutex })
}

/// GalaxyRecord.exe: the recording engine (`--engine <pipe>`), or the standalone controls (with a
/// tray icon), or — when the controls already run (standalone or in Cosmos Taskbar) — hand the
/// arguments to them.
pub fn standalone_main() {
    let start = Instant::now();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("--engine")) {
        if let Some(name) = args.get(1) { crate::rec::engine_main(name); }
        return;
    }
    // the big window is a process of its own, next to the controls wherever they run
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("--studio")) { crate::studio::main(); return; }
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("--studio-check")) {
        if let Some(dir) = args.get(1) { crate::studio::check::main(std::path::Path::new(dir), args.get(2).map(String::as_str)); }
        return;
    }
    if let [a, id, action, ..] = &args[..]
        && a.eq_ignore_ascii_case("--live-action") && id.starts_with(crate::live::Who::Studio.prefix()) { crate::studio::live_action(id, action); return; }
    if args.first().is_some_and(|a| a.eq_ignore_ascii_case("--encoder-check")) {
        if let Some(f) = args.get(1) { crate::rec::encoder_check(std::path::Path::new(f)); }
        return;
    }
    let Some(_mutex) = InstanceMutex::take() else {
        // opened without a wish: the big window can come up right here, which also lets it take the front
        if args.is_empty() && crate::config::big_was_last() && !crate::live::exists(crate::live::Who::Recorder) { crate::studio::main(); return; }
        crate::app::forward(&args);
        return;
    };
    // a tap in the Now Bar after the recorder is gone: there is nothing to act on
    if args.iter().any(|a| a.eq_ignore_ascii_case("--live-action")) { crate::live::clear(crate::live::Who::Recorder); return; }
    // a real start of the standalone controls (not the engine, not a forward): count it for the
    // updater's automatic rollback, before any window or GPU work
    galaxy_update::app_start("Record", env!("CARGO_PKG_VERSION"));
    unsafe { let _ = crate::shell::SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Record")); }
    let (host, _inner) = Host::new(HostHooks::default());
    crate::app::run_ui(host, args, start);
}
