//! Cosmos Desktop — the Windows desktop rebuilt with One UI widgets, an optional own icon grid and
//! optional One UI / video wallpapers, for the Galaxy Book S and x64 PCs.
//!
//! A library so it can run in its own process (GalaxyDesktop.exe) or inside another Cosmos Studio
//! process (Cosmos Taskbar) to save a process: [`run`] starts the desktop on its own thread with its
//! own windows and message loop; all of its state lives on that thread.
//!
//! Safe and reversible: Explorer is never killed or patched. See `layer.rs` for where the windows
//! live and `safety.rs` for what is changed and how it is undone.

mod app;
mod cells;
mod config;
mod cover;
mod desk;
mod gfx;
mod glass;
mod grid;
mod jobs;
mod layer;
mod link;
mod menu;
mod net;
mod perf;
mod power;
mod safety;
mod settings_ui;
#[cfg(test)]
mod snapshot;
mod shellicon;
mod surface;
mod textures;
mod theme;
mod util;
mod wallpaper;
mod wic;
mod widgets;
mod wmi;

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateMutexW, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub(crate) const HUB_CLASS: PCWSTR = w!("GalaxyStudio.Desktop.Hub");
pub(crate) const SCREEN_CLASS: PCWSTR = w!("GalaxyStudio.Desktop");
pub(crate) const WALL_CLASS: PCWSTR = w!("GalaxyStudio.Desktop.Wallpaper");
pub(crate) const SETTINGS_CLASS: PCWSTR = w!("GalaxyStudio.Desktop.Settings");
pub(crate) const MENU_CLASS: PCWSTR = w!("GalaxyStudio.Desktop.Menu");

/// Commands for a running desktop (also across processes): PostMessage(hub, WM_CMD, cmd, 0).
pub const WM_CMD: u32 = WM_APP + 10;
pub const CMD_QUIT: usize = 1;
pub const CMD_SETTINGS: usize = 2;
pub const CMD_EDIT: usize = 3;
/// Restore the Windows desktop (icons, wallpaper, start-up entry) and quit.
pub const CMD_RESTORE: usize = 4;

/// Window roles in GWLP_USERDATA.
pub(crate) const KIND_HUB: isize = 1;
pub(crate) const KIND_SCREEN: isize = 2;
pub(crate) const KIND_WALL: isize = 3;
pub(crate) const KIND_SETTINGS: isize = 4;
pub(crate) const KIND_MENU: isize = 5;

static RUNNING: AtomicBool = AtomicBool::new(false);
/// The desktop's own Updates card already handed a downloaded update to Cosmos Update at exit.
pub(crate) static UPDATE_HANDLED: AtomicBool = AtomicBool::new(false);

/// True when quitting already started Cosmos Update (GalaxyDesktop.exe then does nothing more).
pub fn update_handled() -> bool { UPDATE_HANDLED.load(Ordering::SeqCst) }
static HUB: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static APP: RefCell<Option<app::App>> = const { RefCell::new(None) };
    /// Messages that arrived while the app was busy (re-entrancy from a COM call); replayed by the loop.
    static MISSED: RefCell<Vec<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn kind(h: HWND) -> isize { unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } }

/// One of our widget windows? (Only this process: others may keep anything in GWLP_USERDATA.)
pub(crate) fn is_screen(h: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    pid == std::process::id() && kind(h) == KIND_SCREEN
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        // owner-drawn parts of the shell's context menu ("Send to", "Open with")
        if let Some(r) = grid::shell::menu_message(msg, w, l) { return r; }
        let k = kind(h);
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            // desktop windows stay right above the desktop, whatever activates them
            // (our wallpaper window too, while it isn't inside Explorer's WorkerW)
            WM_WINDOWPOSCHANGING if k == KIND_SCREEN || (k == KIND_WALL && layer::NO_EXPLORER.load(Ordering::Relaxed) && GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CHILD.0 == 0) => {
                let wp = &mut *(l.0 as *mut WINDOWPOS);
                if wp.flags.0 & SWP_NOZORDER.0 == 0 {
                    match layer::z_spot(h, k == KIND_WALL) { Some(after) => wp.hwndInsertAfter = after, None => wp.flags |= SWP_NOZORDER }
                }
                return LRESULT(0);
            }
            WM_MOUSEACTIVATE if k == KIND_WALL => return LRESULT(MA_NOACTIVATE as isize),
            WM_DPICHANGED if k == KIND_SETTINGS => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION if w.0 != 0 && k == KIND_HUB => safety::emergency_restore(),
            _ => {}
        }
        let handled = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut g) => g.as_mut().map(|app| app.on_message(h, msg, w, l)),
            Err(_) => {
                if msg != WM_MOUSEMOVE && msg != WM_SETCURSOR && msg != WM_NCHITTEST && (msg >= WM_APP || msg == WM_TIMER || msg == WM_LBUTTONUP) {
                    MISSED.with(|m| m.borrow_mut().push((h, msg, w, l)));
                    return Some(Some(LRESULT(0)));
                }
                None
            }
        });
        match handled {
            Some(Some(r)) => r,
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

fn register_classes() {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        for c in [HUB_CLASS, SCREEN_CLASS, WALL_CLASS, SETTINGS_CLASS, MENU_CLASS] {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_DBLCLKS,
                lpfnWndProc: Some(wndproc),
                hInstance: inst.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                hIcon: LoadIconW(Some(inst.into()), PCWSTR(1 as _)).unwrap_or_default(),
                hbrBackground: HBRUSH::default(),
                lpszClassName: c,
                ..Default::default()
            };
            RegisterClassExW(&wc);
        }
    }
}

pub(crate) fn create_window(class: PCWSTR, title: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, k: isize, owner: Option<HWND>) -> Option<HWND> {
    unsafe {
        let h = CreateWindowExW(ex, class, title, style, 0, 0, 10, 10, owner, None, Some(GetModuleHandleW(None).ok()?.into()), None).ok()?;
        SetWindowLongPtrW(h, GWLP_USERDATA, k);
        Some(h)
    }
}

/// A running desktop.
pub struct DesktopHandle { thread: Option<std::thread::JoinHandle<()>> }

impl DesktopHandle {
    fn post(&self, cmd: usize) {
        let h = HUB.load(Ordering::SeqCst);
        let h = if h != 0 { HWND(h as _) } else { unsafe { FindWindowW(HUB_CLASS, None) }.unwrap_or_default() };
        if !h.is_invalid() { unsafe { let _ = PostMessageW(Some(h), WM_CMD, WPARAM(cmd), LPARAM(0)); } }
    }
    pub fn quit(&self) { self.post(CMD_QUIT); }
    pub fn open_settings(&self) { self.post(CMD_SETTINGS); }
    pub fn edit_widgets(&self) { self.post(CMD_EDIT); }
    /// Undo everything (icons, wallpaper, start-up entry) and quit.
    pub fn restore_windows_desktop(&self) { self.post(CMD_RESTORE); }
    /// False when another desktop was already running (this handle only forwards commands).
    pub fn is_owner(&self) -> bool { self.thread.is_some() }
    /// Wait until the desktop has quit.
    pub fn join(mut self) { if let Some(t) = self.thread.take() { let _ = t.join(); } }
}

/// Start Cosmos Desktop on its own thread. `hwnd_parent_opt`: a window of the host process (e.g.
/// Cosmos Taskbar) — it owns our Settings window and is posted the registered message
/// "GalaxyStudio.Desktop.Exited" when the desktop quits. If a desktop already runs (in any
/// process), its Settings open instead and the returned handle only forwards commands.
pub fn run(hwnd_parent_opt: Option<isize>) -> DesktopHandle {
    let started = Instant::now();
    gfx::shader_cache::init(util::data_dir().join("shaders"));
    unsafe {
        let m = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Desktop"));
        if GetLastError() == ERROR_ALREADY_EXISTS || RUNNING.swap(true, Ordering::SeqCst) {
            let h = DesktopHandle { thread: None };
            h.open_settings();
            return h;
        }
        // the handle stays open for the life of the process (a second desktop would fight over
        // the same layers); it is never closed on purpose
        let _ = m;
    }
    let parent = hwnd_parent_opt;
    let t = std::thread::Builder::new().name("galaxy-desktop".into()).spawn(move || {
        desktop_thread(parent.map(|p| HWND(p as _)), started);
        RUNNING.store(false, Ordering::SeqCst);
        if let Some(p) = parent {
            unsafe {
                let m = RegisterWindowMessageW(w!("GalaxyStudio.Desktop.Exited"));
                let _ = PostMessageW(Some(HWND(p as _)), m, WPARAM(0), LPARAM(0));
            }
        }
    }).ok();
    DesktopHandle { thread: t }
}

/// `GalaxyDesktop.exe --restore` without a running desktop: put everything back.
pub fn restore_offline() {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    safety::restore_explorer_icons(true);
    safety::set_autostart(false);
}

/// Send a command to a desktop running in another process. False if none runs.
pub fn send_command(cmd: usize) -> bool {
    let h = unsafe { FindWindowW(HUB_CLASS, None) }.unwrap_or_default();
    if h.is_invalid() { return false; }
    unsafe { PostMessageW(Some(h), WM_CMD, WPARAM(cmd), LPARAM(0)).is_ok() }
}

pub fn message(text: &str, error: bool) { util::message(text, error) }

fn desktop_thread(parent: Option<HWND>, started: Instant) {
    unsafe {
        // STA + OLE: drag & drop, the clipboard and shell menus need it
        let _ = windows::Win32::System::Ole::OleInitialize(None);
        let _ = windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    safety::install_crash_guards();
    register_classes();
    let Some(hub) = create_window(HUB_CLASS, w!("Cosmos Desktop"), WS_EX_TOOLWINDOW, WS_POPUP, KIND_HUB, None) else {
        return util::message("Cosmos Desktop couldn't create its windows.", true);
    };
    HUB.store(hub.0 as isize, Ordering::SeqCst);
    jobs::set_hub(hub);
    match app::App::new(hub, parent, started) {
        Ok(a) => APP.with(|s| *s.borrow_mut() = Some(a)),
        Err(e) => {
            safety::emergency_restore();
            return util::message(&format!("Cosmos Desktop couldn't start:\n\n{e}"), true);
        }
    }
    run_loop();
    APP.with(|s| { if let Some(mut a) = s.borrow_mut().take() { a.shutdown(); } });
    safety::emergency_restore();
    unsafe { let _ = DestroyWindow(hub); }
    HUB.store(0, Ordering::SeqCst);
    unsafe { windows::Win32::System::Ole::OleUninitialize(); }
}

fn with_app<R>(f: impl FnOnce(&mut app::App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

fn run_loop() {
    let mut msg = MSG::default();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT { return; }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        // replay what arrived while the app was busy
        let missed: Vec<_> = MISSED.with(|m| std::mem::take(&mut *m.borrow_mut()));
        for (h, m, w, l) in missed { with_app(|a| a.on_message(h, m, w, l)); }
        // modal Windows UI (menus, dialogs, drag & drop) runs with the app *not* borrowed, so the
        // messages Windows dispatches meanwhile reach it normally
        if let Some(job) = with_app(|a| a.take_modal()).flatten() {
            let res = job();
            with_app(|a| a.finish_modal(res));
            continue;
        }
        let Some((next, handles)) = with_app(|a| (a.tick(), a.wait_handles())) else { return };
        let now = Instant::now();
        let timeout = match next {
            Some(t) if t <= now => {
                // animating: pace frames to the display (DWM) instead of spinning
                unsafe { let _ = windows::Win32::Graphics::Dwm::DwmFlush(); }
                continue;
            }
            Some(t) => (t - now).as_millis().min(u32::MAX as u128 - 1) as u32,
            None => INFINITE,
        };
        let r = unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i < handles.len() { with_app(|a| a.on_handle(i)); }
        else if r == WAIT_FAILED {
            // a watched folder's handle went bad: never spin on it
            std::thread::sleep(std::time::Duration::from_millis(100));
            with_app(|a| a.rewatch());
        }
    }
}
