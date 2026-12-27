//! Cosmos Taskbar — a fast, light replacement for the Windows 11 taskbar.
//!
//! A normal per-user app: it registers as an AppBar at the bottom of the screen and sets the
//! Windows taskbar to auto-hide (restored on quit, crash, sign-out or `--restore`). No admin,
//! no services, no injection into Explorer.
//!
//! Raw Win32 + egui on Direct3D 11 / DirectComposition. One UI thread that sleeps in
//! MsgWaitForMultipleObjectsEx until Windows reports something; frames are drawn only for input,
//! window events, notifications and running animations.

#![windows_subsystem = "windows"]

/// The version shown and reported to Cosmos Update (four parts for hotfixes; Cargo needs semver).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

mod app;
mod appbar;
mod art;
mod config;
mod control;
mod gfx;
mod hang;
mod hooks;
mod display;
mod ffi;
mod icons;
mod keys;
mod keywatch;
mod keys_logic;
mod launcher;
mod modules;
mod morph;
mod musicbar;
mod link;
mod nowbar;
mod outside;
mod perf;
mod flight;
mod fullscreen;
mod glass;
mod recordhost;
mod kblight;
mod perfmode;
mod power;
mod safety;
mod search_recent;
mod secondary;
mod sharehost;
mod settings_find;
mod settings_index;
mod shell;
mod shelldesk;
mod shellmode;
mod snap;
mod snap_logic;
mod sound;
mod speedtest;
mod buds;
mod lockbar;
mod buds_proto;
mod spotify;
mod startmenu;
mod startup;
mod status;
mod surface;
mod sysload;
mod tasks;
mod tray;
mod trayfind;
mod trayhost;
mod unread;
mod updates;
mod ui;
mod web;
mod toast_logic;
mod winnotif;
mod wintoast;
mod wintrace;

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::HBRUSH;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

const BAR_CLASS: PCWSTR = w!("GalaxyStudio.Taskbar");
const POPUP_CLASS: PCWSTR = w!("GalaxyStudio.Taskbar.Popup");
const GUARD_CLASS: PCWSTR = w!("GalaxyStudio.Taskbar.Edge");
const SETTINGS_CLASS: PCWSTR = w!("GalaxyStudio.Taskbar.Settings");

/// Window roles, kept in GWLP_USERDATA so the window procedure can answer some messages
/// without touching app state (they can arrive re-entrantly).
const KIND_BAR: isize = 1;
const KIND_PEEK: isize = 2;
const KIND_MENU: isize = 3;
const KIND_SETTINGS: isize = 4;
const KIND_GUARD: isize = 5;
const KIND_LAUNCHER: isize = 6;
const KIND_PANEL: isize = 7;
const KIND_TRAY: isize = 8;
/// The simple bar on another monitor (behaves like the bar: never activates).
const KIND_SECBAR: isize = 9;

thread_local! {
    static APP: RefCell<Option<app::App>> = const { RefCell::new(None) };
}

fn kind(h: HWND) -> isize { unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) } }

thread_local! {
    /// Our own messages that arrived while the app was busy (re-entrancy from a call that pumps
    /// messages). Queued, not re-posted: re-posting during a modal loop would spin the CPU.
    static PENDING: RefCell<Vec<(HWND, u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
}

/// Our own WM_APP messages and mouse button presses/releases are kept: a lost button-up is a lost
/// click (it never comes again). Moves, the wheel and timers simply come again.
fn deferrable(msg: u32) -> bool {
    (WM_APP..WM_APP + 0x100).contains(&msg)
        || matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP)
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let k = kind(h);
        match msg {
            // the bar and previews never take focus away from the app you are using
            WM_MOUSEACTIVATE if matches!(k, KIND_BAR | KIND_SECBAR | KIND_PEEK | KIND_GUARD) => return LRESULT(MA_NOACTIVATE as isize),
            // keep DWM drawing the "active" material on the never-active bar and banners
            WM_NCACTIVATE if matches!(k, KIND_BAR | KIND_SECBAR | KIND_PEEK) => return DefWindowProcW(h, msg, WPARAM(1), l),
            WM_ACTIVATE if matches!(k, KIND_BAR | KIND_SECBAR) => appbar::notify(h, windows::Win32::UI::Shell::ABM_ACTIVATE),
            WM_WINDOWPOSCHANGED if matches!(k, KIND_BAR | KIND_SECBAR) => appbar::notify(h, windows::Win32::UI::Shell::ABM_WINDOWPOSCHANGED),
            WM_ERASEBKGND => return LRESULT(1),
            WM_DPICHANGED if k == KIND_SETTINGS => {
                let r = &*(l.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            }
            WM_QUERYENDSESSION => return LRESULT(1),
            _ => {}
        }
        let handled = APP.with(|a| match a.try_borrow_mut() {
            Ok(mut g) => g.as_mut().map(|app| { hang::set(hang::MESSAGE); hang::set_msg(msg); let r = app.on_message(h, msg, w, l); app.watch_outside(); hang::set(hang::IDLE); r }),
            Err(_) => {
                if deferrable(msg) { PENDING.with(|p| p.borrow_mut().push((h, msg, w, l))); }
                Some(Some(LRESULT(0)).filter(|_| deferrable(msg)))
            }
        });
        match handled {
            Some(Some(r)) => r,
            _ => DefWindowProcW(h, msg, w, l),
        }
    }
}

fn register_class(name: PCWSTR) {
    unsafe {
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: LoadIconW(Some(GetModuleHandleW(None).unwrap_or_default().into()), PCWSTR(1 as _)).unwrap_or_default(),
            hbrBackground: HBRUSH::default(),
            lpszClassName: name,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

fn create(class: PCWSTR, title: PCWSTR, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, k: isize) -> Option<HWND> {
    unsafe {
        let h = CreateWindowExW(ex, class, title, style, 0, 0, 10, 10, None, None, Some(GetModuleHandleW(None).ok()?.into()), None).ok()?;
        SetWindowLongPtrW(h, GWLP_USERDATA, k);
        Some(h)
    }
}

/// Settings is a normal window with a title bar (activatable, shows in Alt+Tab).
pub fn create_settings_window() -> Option<HWND> {
    create(SETTINGS_CLASS, w!("Cosmos Taskbar settings"), WS_EX_NOREDIRECTIONBITMAP, WS_OVERLAPPEDWINDOW, KIND_SETTINGS)
}

/// The notification panel window: created on first open, destroyed 30 s after closing.
pub fn create_panel_window() -> Option<HWND> {
    let h = create(POPUP_CLASS, w!("Cosmos notifications"), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_PANEL)?;
    app::apply_backdrop(h, None, false, false);
    // files dropped on its Quick Share tile go to Cosmos Share
    unsafe { windows::Win32::UI::Shell::DragAcceptFiles(h, true); }
    Some(h)
}

/// A simple bar for another monitor: created when that monitor appears, destroyed with it.
pub fn create_secondary_bar_window() -> Option<HWND> {
    let h = create(POPUP_CLASS, w!("Cosmos Taskbar (other screen)"), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_SECBAR)?;
    app::apply_backdrop(h, None, false, true);
    Some(h)
}

/// `--quit`: ask a running instance to quit (it restores the Windows taskbar) and wait for it.
fn quit_running() {
    let running = unsafe { FindWindowW(BAR_CLASS, None) }.unwrap_or_default();
    if running.is_invalid() { return; }
    unsafe { let _ = PostMessageW(Some(running), app::WM_CMD_QUIT, WPARAM(0), LPARAM(0)); }
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if unsafe { !IsWindow(Some(running)).as_bool() } { break; }
    }
}

fn run_restore() {
    // a running instance restores everything itself when it quits
    let running = unsafe { FindWindowW(BAR_CLASS, None) }.unwrap_or_default();
    if !running.is_invalid() {
        unsafe { let _ = PostMessageW(Some(running), app::WM_CMD_QUIT, WPARAM(0), LPARAM(0)); }
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if unsafe { !IsWindow(Some(running)).as_bool() } { break; }
        }
    }
    safety::restore_stock_taskbar(true);
    // also after a run that was killed: its notification changes may still be there
    safety::restore_windows_notifications();
    flight::heal();
    safety::message("The Windows taskbar is back to normal.", false);
}

fn main() {
    let started = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    if let Some(i) = args.iter().position(|a| a == "--test-flight") { if let Some(f) = args.get(i + 1) { morph::self_test(f); } return; }
    if has("--restore") { return run_restore(); }
    if has("--quit") { return quit_running(); }
    if has("--restore-explorer") {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        return shellmode::restore_explorer_cli();
    }
    if has("--enable-shell") {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        return shellmode::enable_shell_cli();
    }
    // Winlogon starts `--shell`: this process only watches the real shell (failsafe)
    if has("--shell") { shellmode::run_watchdog(); }
    let shell_child = has("--shell-child");
    // restarted by the hang watchdog: let the hung instance finish exiting first
    if has("--after-hang") { std::thread::sleep(std::time::Duration::from_millis(1500)); }
    if has("--safe") { modules::set_safe(); }
    hang::set_origin(if has("--after-hang") { "restarted after a hang" } else if has("--safe") { "started with --safe" } else { "started" });

    // one bar at a time: a second start opens the running one's Settings
    unsafe {
        let _m = CreateMutexW(None, false, w!("Local\\GalaxyStudio.Taskbar"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let h = FindWindowW(BAR_CLASS, None).unwrap_or_default();
            if !h.is_invalid() { let _ = PostMessageW(Some(h), app::WM_CMD_SETTINGS, WPARAM(0), LPARAM(0)); }
            return;
        }
        std::mem::forget(_m); // held for the life of the process
    }
    // Cosmos Update: count this start (a broken new version rolls back after repeated failures).
    // Only here, after the single-instance check: a second start that just opens the running
    // bar's Settings is not a start of this version and must not count as a failed one.
    galaxy_update::app_start(updates::APP_ID, VERSION);
    unsafe {
        let _ = windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Taskbar"));
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    safety::install_crash_guards();
    gfx::shader_cache::init(config::suite_dir().join("Taskbar").join("shaders"));

    for c in [BAR_CLASS, POPUP_CLASS, GUARD_CLASS, SETTINGS_CLASS] { register_class(c); }
    // Shell mode: become the shell (shell window, taskman window, tray host) when Explorer isn't
    let mut tray = None;
    if shell_child {
        register_class(w!("Shell_TrayWnd"));
        tray = create(w!("Shell_TrayWnd"), w!(""), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, WS_POPUP, KIND_TRAY);
        // sandboxed apps may add tray icons too
        if let Some(t) = tray {
            unsafe { let _ = ChangeWindowMessageFilterEx(t, WM_COPYDATA, MSGFLT_ALLOW, None); }
            shellmode::show_tray_host(t);
        }
    }
    let tool = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let windows = (|| Some(app::Windows {
        bar: create(BAR_CLASS, w!("Cosmos Taskbar"), tool | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_BAR)?,
        // invisible (alpha 1) but hit-testable: owns the screen's bottom pixel row
        guard: create(GUARD_CLASS, w!(""), tool | WS_EX_LAYERED, WS_POPUP, KIND_GUARD)?,
        peek: create(POPUP_CLASS, w!(""), tool | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_PEEK)?,
        menu: create(POPUP_CLASS, w!(""), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_MENU)?,
        launcher: create(POPUP_CLASS, w!("Cosmos launcher"), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_LAUNCHER)?,
        start: create(POPUP_CLASS, w!("Cosmos Start"), WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_LAUNCHER)?,
        switcher: create(POPUP_CLASS, w!(""), tool | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_PEEK)?,
        banner: create(POPUP_CLASS, w!(""), tool | WS_EX_NOREDIRECTIONBITMAP, WS_POPUP, KIND_PEEK)?,
        tray,
    }))();
    let Some(windows) = windows else { return safety::message("Cosmos Taskbar couldn't create its windows.", true) };
    unsafe { let _ = SetLayeredWindowAttributes(windows.guard, COLORREF(0), 1, LWA_ALPHA); }
    for h in [windows.peek, windows.menu, windows.launcher, windows.banner, windows.start, windows.switcher] { app::apply_backdrop(h, None, false, false); }

    if shell_child {
        let desktop = shelldesk::create();
        if shellmode::try_become_shell(desktop, windows.bar) { shelldesk::show(desktop); }
        else if let Some(t) = windows.tray {
            // Explorer is the shell after all: drop our tray host, behave as a normal AppBar
            unsafe { let _ = DestroyWindow(t); }
        }
    }
    let windows = app::Windows { tray: windows.tray.filter(|_| shellmode::active()), ..windows };

    let bar_hwnd = windows.bar;
    // drag files onto the bar to send them with Quick Share
    unsafe { windows::Win32::UI::Shell::DragAcceptFiles(bar_hwnd, true); }
    match app::App::new(windows, started) {
        Ok(a) => {
            APP.with(|s| *s.borrow_mut() = Some(a));
            // only now can the tray host take the icons apps re-add on TaskbarCreated
            if shellmode::active() { shellmode::broadcast_taskbar_created(); }
            hang::start(bar_hwnd);
            trayfind::start(bar_hwnd); // icons whose apps don't answer that
        }
        Err(e) => {
            safety::emergency_restore();
            // as the shell: no box to wait for, the watchdog brings Explorer
            if shellmode::active() { modules::log(&format!("shell: Cosmos Taskbar couldn't start: {e}")); std::process::exit(5); }
            return safety::message(&format!("Cosmos Taskbar couldn't start:\n\n{e}"), true);
        }
    }

    // Wake when suite.json changes so the theme follows the other Cosmos Studio apps live.
    let suite_dir = config::suite_dir();
    let _ = std::fs::create_dir_all(&suite_dir);
    // Now Bar: Cosmos apps publish live activities as files here
    let live = nowbar::live_dir();
    let _ = std::fs::create_dir_all(&live);
    let watch = |dir: &std::path::Path| {
        let w = HSTRING::from(dir.as_os_str());
        Some(unsafe { ffi::FindFirstChangeNotificationW(PCWSTR(w.as_ptr()), false.into(), ffi::FILE_NOTIFY_CHANGE_LAST_WRITE | ffi::FILE_NOTIFY_CHANGE_FILE_NAME) })
            .filter(|h| !h.is_invalid() && h.0 as isize != -1)
    };
    let (suite_w, live_w) = (watch(&suite_dir), watch(&live));
    // the Start menu folders (yours and all users'): installs and uninstalls refresh the app list
    let start_w: Vec<HANDLE> = [std::env::var_os("APPDATA"), std::env::var_os("ProgramData")].into_iter().flatten()
        .map(|b| std::path::PathBuf::from(b).join(r"Microsoft\Windows\Start Menu\Programs"))
        .filter_map(|d| {
            let w = HSTRING::from(d.as_os_str());
            let h = unsafe { ffi::FindFirstChangeNotificationW(PCWSTR(w.as_ptr()), true.into(), ffi::FILE_NOTIFY_CHANGE_FILE_NAME | ffi::FILE_NOTIFY_CHANGE_DIR_NAME) };
            (!h.is_invalid() && h.0 as isize != -1).then_some(h)
        }).collect();
    run_loop(suite_w, live_w, musicbar::watch_dir().and_then(|d| watch(&d)), start_w);

    sharehost::stop();
    recordhost::stop();
    APP.with(|s| { if let Some(mut a) = s.borrow_mut().take() { a.shutdown(); } });
    safety::emergency_restore();
    if shellmode::active() {
        // leaving the shell on purpose: our shell/tray windows must be gone before Explorer
        // starts, so it becomes the shell instead of opening a folder window
        destroy_own_windows();
        shellmode::hand_back_to_explorer();
    }
    // Cosmos Share says goodbye to the phones on its own thread
    for _ in 0..20 { if !sharehost::hosted() { break; } std::thread::sleep(std::time::Duration::from_millis(50)); }
    // everything is saved and given back. End here: Windows' own cleanup of its components while
    // our helper threads still run ended in a crash (0xc0000602), and the Shell's watchdog took a
    // normal quit for one
    unsafe { let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0); }
}

/// Destroy every top-level window of this thread (shell window, tray host, bar…).
fn destroy_own_windows() {
    unsafe extern "system" fn each(h: HWND, _: LPARAM) -> windows::core::BOOL { unsafe { let _ = DestroyWindow(h); } windows::core::BOOL(1) }
    unsafe { let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(0)); }
}

/// What a watched folder is.
#[derive(Clone, Copy, PartialEq)]
enum Watched { Suite, Live, Music, StartMenu, Graphics }

fn run_loop(suite: Option<HANDLE>, live: Option<HANDLE>, music: Option<HANDLE>, start_menu: Vec<HANDLE>) {
    let mut msg = MSG::default();
    let mut watched: Vec<(HANDLE, Watched)> = suite.map(|h| (h, Watched::Suite)).into_iter().chain(live.map(|h| (h, Watched::Live))).chain(music.map(|h| (h, Watched::Music)))
        .chain(start_menu.into_iter().map(|h| (h, Watched::StartMenu))).chain(gfx::lost_event().map(|h| (h, Watched::Graphics))).collect();
    let mut handles: Vec<HANDLE> = watched.iter().map(|w| w.0).collect();
    loop {
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT { return; }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let pending: Vec<_> = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
        for (h, m, w, l) in pending {
            hang::mark("pending-message");
            APP.with(|a| { if let Ok(mut g) = a.try_borrow_mut() && let Some(app) = g.as_mut() { let _ = app.on_message(h, m, w, l); } });
        }
        hang::set(hang::DRAW);
        hang::mark("tick");
        let next = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().and_then(|app| { let t = app.tick(); app.watch_outside(); t })));
        hang::set(hang::IDLE);
        let now = Instant::now();
        let timeout = match next {
            Some(t) if t <= now => {
                // animating: pace frames to the display (DWM) instead of spinning
                hang::mark("dwmflush");
                // (at the display's own rate: 144 Hz+ on the desktop, never capped at 60); if DWM
                // can't flush, wait one frame of that rate instead of spinning
                if unsafe { windows::Win32::Graphics::Dwm::DwmFlush() }.is_err() {
                    std::thread::sleep(std::time::Duration::from_secs_f32(surface::motion::frame_s()));
                }
                continue;
            }
            Some(t) => (t - now).as_millis().min(u32::MAX as u128 - 1) as u32,
            None => windows::Win32::System::Threading::INFINITE,
        };
        // a message that came while we were drawing
        if PENDING.with(|p| !p.borrow().is_empty()) { continue; }
        hang::mark("wait");
        let r = unsafe { MsgWaitForMultipleObjectsEx(Some(&handles), timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        let i = r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
        if i < watched.len() {
            let (h, what) = watched[i];
            APP.with(|a| { if let Ok(mut g) = a.try_borrow_mut() && let Some(app) = g.as_mut() {
                match what { Watched::Live => app.on_live_changed(), Watched::Music => app.on_music_changed(), Watched::Suite => app.on_suite_file_changed(), Watched::Graphics => {} /* tick() sees it */, Watched::StartMenu => app.on_start_menu_changed() }
            } });
            // (a folder that was deleted stays "changed" for ever: stop watching it)
            if what != Watched::Graphics && !unsafe { ffi::FindNextChangeNotification(h) }.as_bool() { watched.remove(i); handles.remove(i); }
        }
    }
}
