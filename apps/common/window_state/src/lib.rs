//! Cosmos Studio window & view state restore (shared by every windowed Cosmos app).
//!
//! Every app reopens the way it was left, e.g. maximized.
//! winit/eframe persistence is not enough on Windows (its maximized state is unreliable), so this
//! works on the HWND with Win32's own placement API:
//!
//! * `%LOCALAPPDATA%\GalaxyStudio\<App>\window.json` holds GetWindowPlacement's normal rectangle,
//!   whether the window was maximized (also when it was minimized from maximized), the monitor it was
//!   on (device name + work area) and that monitor's DPI. Written atomically (tmp + rename), 1 s after
//!   the last move/resize (on a small worker thread, so the UI never waits on the disk) and on close.
//! * On start the app creates its window hidden, calls [`WindowState::place`] (SetWindowPlacement
//!   with SW_HIDE: the normal rectangle is set while nothing is on screen), then shows it, maximized
//!   if [`WindowState::place`] says so. A maximized window keeps the saved normal rectangle underneath,
//!   so un-maximizing returns to the old size. Minimized is never restored.
//! * Monitor gone or rectangle off-screen: centred on the primary monitor at the saved size, clamped to
//!   its work area. Scaling changed: the size is scaled by new DPI / saved DPI.
//! * `--reset-window` on the command line deletes window.json (apps must ignore that argument).
//! * Suite-wide switch "Remember window size and position" ([`remember_enabled`] / [`set_remember`],
//!   stored in `%LOCALAPPDATA%\GalaxyStudio\window-restore.json`, shown in Cosmos Settings).
//! * [`view`]: a tiny per-app JSON store for the view state (last tab, panel widths, folder, ...).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The command-line flag that forgets the saved window state.
pub const RESET_FLAG: &str = "--reset-window";

/// `%LOCALAPPDATA%\GalaxyStudio`
pub fn suite_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("GalaxyStudio")
}

/// `%LOCALAPPDATA%\GalaxyStudio\<App>`
pub fn app_dir(app: &str) -> PathBuf {
    suite_dir().join(app)
}

/// Write a file atomically: a crash or power loss leaves either the old or the new file, never half of one.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    replace(path, bytes, true)
}

/// Write next to `path`, then rename over it. `sync`: on the disk before the rename (a few ms, and
/// without it a power cut can leave an empty file). The temporary file goes again if anything fails.
fn replace(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};
    // a name of its own for every write: two at once (the save thread and closing) can't mix
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    let tmp = PathBuf::from(tmp);
    let written = std::fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            if sync { f.sync_all() } else { Ok(()) }
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

#[derive(Serialize, Deserialize, Default)]
struct RememberFile {
    remember: bool,
}

/// "Remember window size and position" (on unless switched off in Cosmos Settings).
pub fn remember_enabled() -> bool {
    std::fs::read(suite_dir().join("window-restore.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<RememberFile>(&b).ok())
        .map(|f| f.remember)
        .unwrap_or(true)
}

/// Switch remembering on/off for every Cosmos app. Switching it off also forgets what was saved.
pub fn set_remember(on: bool) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(&RememberFile { remember: on }).unwrap_or_default();
    write_atomic(&suite_dir().join("window-restore.json"), &bytes)?;
    if !on {
        if let Ok(entries) = std::fs::read_dir(suite_dir()) {
            for e in entries.flatten() {
                forget_windows(&e.path());
            }
        }
    }
    Ok(())
}

/// Delete the saved windows of one app: window.json and window-<kind>.json.
fn forget_windows(app_dir: &Path) {
    let Ok(files) = std::fs::read_dir(app_dir) else { return };
    for f in files.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name == "window.json" || (name.starts_with("window-") && name.ends_with(".json")) {
            let _ = std::fs::remove_file(f.path());
        }
    }
}

/// True when the process was started with `--reset-window`.
pub fn reset_requested() -> bool {
    std::env::args_os().skip(1).any(|a| a == RESET_FLAG)
}

/// What window.json holds. Rectangles are `[left, top, right, bottom]`; `normal` is in the workspace
/// coordinates GetWindowPlacement/SetWindowPlacement use.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Saved {
    pub normal: [i32; 4],
    pub maximized: bool,
    #[serde(default)]
    pub monitor: String,
    #[serde(default)]
    pub work: [i32; 4],
    #[serde(default = "default_dpi")]
    pub dpi: u32,
}

fn default_dpi() -> u32 {
    96
}

/// One window's saved state. `kind` separates the windows of multi-window apps ("main" otherwise).
pub struct WindowState {
    path: PathBuf,
    enabled: bool,
    saved: Option<Saved>,
    #[cfg(windows)]
    worker: std::cell::OnceCell<std::sync::mpsc::Sender<()>>,
    #[cfg(windows)]
    hwnd: std::cell::Cell<isize>,
}

impl WindowState {
    /// The main window of `app` (folder name under %LOCALAPPDATA%\GalaxyStudio, e.g. "Gallery").
    pub fn load(app: &str) -> Self {
        Self::load_kind(app, "main")
    }

    /// A window of `app` that is not its main window (e.g. "viewer").
    pub fn load_kind(app: &str, kind: &str) -> Self {
        let file = if kind == "main" { "window.json".to_string() } else { format!("window-{kind}.json") };
        let path = app_dir(app).join(file);
        if reset_requested() {
            let _ = std::fs::remove_file(&path);
        }
        let enabled = remember_enabled();
        let saved = if enabled {
            std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        } else {
            None
        };
        WindowState {
            path,
            enabled,
            saved,
            #[cfg(windows)]
            worker: std::cell::OnceCell::new(),
            #[cfg(windows)]
            hwnd: std::cell::Cell::new(0),
        }
    }

    /// Whether a saved state will be applied by [`WindowState::place`].
    pub fn has_saved(&self) -> bool {
        self.saved.is_some()
    }

    pub fn saved(&self) -> Option<&Saved> {
        self.saved.as_ref()
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MonitorFromWindow, HMONITOR, MONITORINFO, MONITORINFOEXW,
        MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowPlacement, IsIconic, IsZoomed, SetWindowPlacement, SW_HIDE, WINDOWPLACEMENT, WINDOWPLACEMENT_FLAGS,
        WPF_RESTORETOMAXIMIZED,
    };

    struct Mon {
        name: String,
        monitor: RECT,
        work: RECT,
        dpi: u32,
    }

    fn monitor(h: HMONITOR) -> Option<Mon> {
        if h.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !unsafe { GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
            return None;
        }
        let len = mi.szDevice.iter().position(|&c| c == 0).unwrap_or(mi.szDevice.len());
        let (mut dx, mut dy) = (96u32, 96u32);
        let dpi = if unsafe { GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) }.is_ok() { dx } else { 96 };
        Some(Mon {
            name: String::from_utf16_lossy(&mi.szDevice[..len]),
            monitor: mi.monitorInfo.rcMonitor,
            work: mi.monitorInfo.rcWork,
            dpi: dpi.max(48),
        })
    }

    fn arr(r: RECT) -> [i32; 4] {
        [r.left, r.top, r.right, r.bottom]
    }

    fn rect(a: [i32; 4]) -> RECT {
        RECT { left: a[0], top: a[1], right: a[2], bottom: a[3] }
    }

    /// Workspace -> screen offset of a monitor (non-zero only when a taskbar sits on its left/top edge).
    fn ws_offset(m: &Mon) -> (i32, i32) {
        (m.work.left - m.monitor.left, m.work.top - m.monitor.top)
    }

    /// Clamp a w x h window into `work`, keeping (x, y) when it fits, and return it in screen coordinates.
    fn fit(x: i32, y: i32, w: i32, h: i32, work: RECT) -> RECT {
        let w = w.clamp(320, (work.right - work.left).max(320));
        let h = h.clamp(240, (work.bottom - work.top).max(240));
        let x = x.clamp(work.left, (work.right - w).max(work.left));
        let y = y.clamp(work.top, (work.bottom - h).max(work.top));
        RECT { left: x, top: y, right: x + w, bottom: y + h }
    }

    /// The normal rectangle to use, in workspace coordinates, for a saved state on today's monitors.
    pub(super) fn target_rect(s: &Saved) -> RECT {
        let n = rect(s.normal);
        let (w0, h0) = (n.right - n.left, n.bottom - n.top);
        // The monitor the saved rectangle is on (workspace ~ screen; the offset is corrected below).
        let found = monitor(unsafe { MonitorFromRect(&n, MONITOR_DEFAULTTONULL) });
        if let Some(m) = found {
            let (ox, oy) = ws_offset(&m);
            let scr = RECT { left: n.left + ox, top: n.top + oy, right: n.right + ox, bottom: n.bottom + oy };
            // Visible enough to grab: at least 64 x 32 px of it inside the work area.
            let iw = scr.right.min(m.work.right) - scr.left.max(m.work.left);
            let ih = scr.bottom.min(m.work.bottom) - scr.top.max(m.work.top);
            if iw >= 64 && ih >= 32 {
                // Same monitor but its scaling changed (or a different monitor): keep the physical look.
                let scale = if s.dpi > 0 && s.dpi != m.dpi { m.dpi as f64 / s.dpi as f64 } else { 1.0 };
                let (w, h) = ((w0 as f64 * scale).round() as i32, (h0 as f64 * scale).round() as i32);
                let r = fit(scr.left, scr.top, w, h, m.work);
                return RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy };
            }
        }
        // Monitor gone or off-screen: centre on the primary monitor at the saved size.
        let p = monitor(unsafe { MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) });
        let Some(p) = p else { return n };
        let scale = if s.dpi > 0 { p.dpi as f64 / s.dpi as f64 } else { 1.0 };
        let (w, h) = ((w0 as f64 * scale).round() as i32, (h0 as f64 * scale).round() as i32);
        let ww = p.work.right - p.work.left;
        let wh = p.work.bottom - p.work.top;
        let r = fit(p.work.left + (ww - w) / 2, p.work.top + (wh - h) / 2, w, h, p.work);
        let (ox, oy) = ws_offset(&p);
        RECT { left: r.left - ox, top: r.top - oy, right: r.right - ox, bottom: r.bottom - oy }
    }

    /// Read the live placement of `hwnd`.
    pub(super) fn capture(hwnd: HWND) -> Option<Saved> {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        unsafe { GetWindowPlacement(hwnd, &mut wp) }.ok()?;
        let n = wp.rcNormalPosition;
        if n.right - n.left < 50 || n.bottom - n.top < 50 {
            return None;
        }
        let maximized = unsafe {
            IsZoomed(hwnd).as_bool() || (IsIconic(hwnd).as_bool() && (wp.flags.0 & WPF_RESTORETOMAXIMIZED.0) != 0)
        };
        let m = monitor(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        Some(Saved {
            normal: arr(n),
            maximized,
            monitor: m.as_ref().map(|m| m.name.clone()).unwrap_or_default(),
            work: m.as_ref().map(|m| arr(m.work)).unwrap_or_default(),
            dpi: if dpi > 0 { dpi } else { m.map(|m| m.dpi).unwrap_or(96) },
        })
    }

    /// Set the normal rectangle while the window stays hidden.
    pub(super) fn set_hidden(hwnd: HWND, r: RECT) {
        let wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            flags: WINDOWPLACEMENT_FLAGS(0),
            showCmd: SW_HIDE.0 as u32,
            ptMinPosition: POINT { x: -1, y: -1 },
            ptMaxPosition: POINT { x: -1, y: -1 },
            rcNormalPosition: r,
        };
        // Twice: moving onto a monitor with another DPI makes the window rescale itself
        // (WM_DPICHANGED); the second call puts back the exact saved rectangle at the new DPI.
        unsafe {
            let _ = SetWindowPlacement(hwnd, &wp);
            let _ = SetWindowPlacement(hwnd, &wp);
        }
    }
}

#[cfg(windows)]
impl WindowState {
    /// Call once, right after creating the window **hidden** and before showing it. Moves it (still
    /// hidden) to the saved normal rectangle, clamped to today's monitors, and starts tracking it.
    /// Returns whether to show it maximized: the saved state, or `default_maximized` when nothing
    /// was saved. The caller shows the window afterwards (winit: `set_maximized(max)` then
    /// `set_visible(true)`, so winit's own idea of the window state stays right).
    pub fn place(&self, hwnd: windows::Win32::Foundation::HWND, default_maximized: bool) -> bool {
        self.hwnd.set(hwnd.0 as isize);
        match &self.saved {
            Some(s) => {
                win::set_hidden(hwnd, win::target_rect(s));
                s.maximized
            }
            None => default_maximized,
        }
    }

    /// [`WindowState::place`] for a raw HWND value (apps built on another `windows` crate version).
    pub fn place_raw(&self, hwnd: isize, default_maximized: bool) -> bool {
        self.place(windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void), default_maximized)
    }

    /// Track a window that was placed some other way (no restore), so its state is still saved.
    pub fn track(&self, hwnd: windows::Win32::Foundation::HWND) {
        self.hwnd.set(hwnd.0 as isize);
    }

    /// The window moved, was resized, maximized or restored: saved 1 s after the last change.
    pub fn changed(&self) {
        if !self.enabled || self.hwnd.get() == 0 {
            return;
        }
        let tx = self.worker.get_or_init(|| {
            let (tx, rx) = std::sync::mpsc::channel::<()>();
            let path = self.path.clone();
            let hwnd = self.hwnd.get();
            let _ = std::thread::Builder::new().name("window-state".into()).spawn(move || {
                // Debounce: wait for the first change, then for 1 s without further changes.
                while rx.recv().is_ok() {
                    loop {
                        match rx.recv_timeout(std::time::Duration::from_secs(1)) {
                            Ok(()) => continue,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    let h = windows::Win32::Foundation::HWND(hwnd as *mut core::ffi::c_void);
                    if let Some(s) = win::capture(h) {
                        let _ = write_atomic(&path, &serde_json::to_vec_pretty(&s).unwrap_or_default());
                    }
                }
            });
            tx
        });
        let _ = tx.send(());
    }

    /// Save right now (on close / before exit; the window must still exist).
    pub fn save_now(&self) {
        if !self.enabled || self.hwnd.get() == 0 {
            return;
        }
        let h = windows::Win32::Foundation::HWND(self.hwnd.get() as *mut core::ffi::c_void);
        if let Some(s) = win::capture(h) {
            let _ = write_atomic(&self.path, &serde_json::to_vec_pretty(&s).unwrap_or_default());
        }
    }
}

/// Per-app view state (last tab, panel widths, folder, ...) in `%LOCALAPPDATA%\GalaxyStudio\<App>\view.json`.
/// Apps keep a `#[derive(Serialize, Deserialize, Default, PartialEq, Clone)] #[serde(default)]` struct,
/// load it once at start and call [`view::Store::update`] whenever it may have changed (cheap: it only
/// writes when the value differs from the last one written).
pub mod view {
    use super::*;
    use serde::de::DeserializeOwned;

    pub struct Store<T> {
        path: PathBuf,
        last: T,
        enabled: bool,
    }

    impl<T: Serialize + DeserializeOwned + Default + PartialEq + Clone> Store<T> {
        /// Load (or default). `--reset-window` and the "Remember" switch apply to the view too.
        pub fn load(app: &str) -> (Self, T) {
            let path = app_dir(app).join("view.json");
            if reset_requested() {
                let _ = std::fs::remove_file(&path);
            }
            let enabled = remember_enabled();
            let v: T = if enabled {
                std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
            } else {
                T::default()
            };
            (Store { path, last: v.clone(), enabled }, v)
        }

        /// Write `v` if it changed since the last write.
        pub fn update(&mut self, v: &T) {
            if !self.enabled || *v == self.last {
                return;
            }
            self.last = v.clone();
            // called from the UI: no waiting for the disk (after a power cut the view may start fresh)
            let dir = self.path.parent().map(std::fs::create_dir_all);
            if !matches!(dir, Some(Err(_))) {
                let _ = replace(&self.path, &serde_json::to_vec_pretty(v).unwrap_or_default(), false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("galaxy-window-state-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn names(d: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }

    #[test]
    fn writes_at_the_same_time_never_mix() {
        let d = dir("mix");
        let f = d.join("window.json");
        std::thread::scope(|s| {
            for i in 0..8u8 {
                let f = &f;
                s.spawn(move || (0..20).for_each(|_| write_atomic(f, &vec![b'a' + i; 5000]).unwrap()));
            }
        });
        let b = std::fs::read(&f).unwrap();
        assert!(b.len() == 5000 && b.iter().all(|c| *c == b[0]));
        assert_eq!(names(&d), ["window.json"]);
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let d = dir("failed");
        std::fs::create_dir_all(d.join("settings.json").join("in the way")).unwrap();
        assert!(write_atomic(&d.join("settings.json"), b"x").is_err());
        assert_eq!(names(&d), ["settings.json"]);
    }

    #[test]
    fn switching_off_forgets_every_window() {
        let d = dir("forget");
        for f in ["window.json", "window-viewer.json", "view.json", "settings.json"] {
            write_atomic(&d.join(f), b"{}").unwrap();
        }
        forget_windows(&d);
        assert_eq!(names(&d), ["settings.json", "view.json"]);
    }
}
