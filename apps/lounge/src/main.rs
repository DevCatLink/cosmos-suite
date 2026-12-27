//! Cosmos Lounge — the official Discord in its own native window (Cosmos Suite).
//! Unofficial; not affiliated with Discord. A browser shell only: WebView2 shows
//! https://discord.com/app, the app adds a One UI title bar, Windows toasts, the unread badge, the
//! tray and downloads. Pure Win32 + Direct2D.
#![windows_subsystem = "windows"]

mod app;
mod call;
mod check;
mod config;
#[path = "../../common/webview/draw.rs"]
mod draw;
mod events;
mod look;
#[path = "../../common/webview/menu.rs"]
#[allow(dead_code)] // no account rows here
mod menu;
mod notify;
mod perf;
mod policy;
#[path = "../../common/webview/recover.rs"]
mod recover;
mod sheet;
mod theme;
mod titlebar;
mod util;
mod web;

use std::cell::RefCell;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWINDOWATTRIBUTE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, GetSystemMetricsForDpi, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use app::{App, CHROME, Popup};
use events::{Ev, WM_QUEUE, post};
use titlebar::{Hit, TITLE_H};
use util::wide;

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_NCMOUSELEAVE: u32 = 0x02A2;
const CLASS: PCWSTR = w!("GalaxyStudio.Lounge");
const COPYDATA_ARGS: usize = 0x4753_4C47; // "GSLG"

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    /// Registered window messages: TaskbarCreated, TaskbarButtonCreated, GalaxyStudio.SettingsChanged.
    static MSGS: std::cell::Cell<(u32, u32, u32)> = const { std::cell::Cell::new((0, 0, 0)) };
}

/// Runs `f` on the App unless it is already in use further up the stack (re-entrant window message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Menus and the sheet run or create their own windows, so they are shown with the App not borrowed.
fn show_popup(hwnd: HWND, p: Popup) {
    unsafe {
        match p {
            Popup::Error(msg) => {
                let m = wide(&msg);
                MessageBoxW(Some(hwnd), PCWSTR(m.as_ptr()), w!("Cosmos Lounge"), MB_ICONERROR | MB_OK);
            }
            Popup::Sheet { right, top, model } => { sheet::open(hwnd, right, top, model); with_app(|a| a.invalidate()); }
            Popup::TrayMenu { x, y, autostart, muted } => {
                use menu::Item;
                let items = vec![
                    Item::header("Cosmos Lounge"),
                    Item::new(app::MENU_OPEN, "\u{E8A7}", "Open"),
                    Item::new(app::MENU_AUTOSTART, if autostart { "\u{E73E}" } else { "" }, "Start with Windows"),
                    Item::new(app::MENU_MUTE, if muted { "\u{E73E}" } else { "" }, "Mute sound"),
                    Item::sep(),
                    Item::new(app::MENU_QUIT, "\u{E7E8}", "Quit").key("Ctrl+Q"),
                ];
                if let Some(id) = menu::track(hwnd, x, y, items, theme::PAL) { post(Ev::Menu(id)); }
            }
        }
    }
}

fn drain_queue(hwnd: HWND) {
    events::queue_drained();
    while let Some(ev) = events::pop() {
        let r = APP.with(move |a| match a.try_borrow_mut() {
            Ok(mut g) => Ok(g.as_mut().and_then(|app| app.handle(ev))),
            Err(_) => Err(ev),
        });
        match r {
            Ok(Some(p)) => show_popup(hwnd, p),
            Ok(None) => {}
            Err(ev) => { events::push_front(ev); break; }
        }
    }
}

fn xy(lp: LPARAM) -> (i32, i32) { ((lp.0 & 0xFFFF) as i16 as i32, ((lp.0 >> 16) & 0xFFFF) as i16 as i32) }

/// The height of the invisible resize border at the top (our title bar replaces the caption there).
fn frame_y(hwnd: HWND) -> i32 {
    unsafe {
        let dpi = GetDpiForWindow(hwnd).max(96);
        GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
    }
}

/// Our own title bar in the client area: caption, snap-layout maximize button (HTMAXBUTTON makes
/// Windows 11 show the snap layouts), the other caption buttons, and the top resize edge.
fn hit_test(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let def = DefWindowProcW(hwnd, msg, wp, lp); // left/right/bottom borders
        let (fullscreen, update_ready) = CHROME.with(|c| c.get());
        if def.0 != HTCLIENT as isize || fullscreen { return def; }
        let (sx, sy) = xy(lp);
        let mut pt = POINT { x: sx, y: sy };
        let _ = ScreenToClient(hwnd, &mut pt);
        let maximized = IsZoomed(hwnd).as_bool();
        if !maximized && pt.y < frame_y(hwnd) {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            let corner = frame_y(hwnd) * 2;
            return LRESULT(if pt.x < corner { HTTOPLEFT } else if pt.x >= rc.right - corner { HTTOPRIGHT } else { HTTOP } as isize);
        }
        let s = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        if (pt.y as f32) >= TITLE_H * s { return def; }
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let code = match titlebar::hit(rc.right as f32 / s, update_ready, pt.x as f32 / s, pt.y as f32 / s) {
            Hit::Close => HTCLOSE,
            Hit::Max => HTMAXBUTTON,
            Hit::Min => HTMINBUTTON,
            Hit::More | Hit::Update => HTCLIENT,
            _ => HTCAPTION,
        };
        LRESULT(code as isize)
    }
}

fn nc_hit(code: usize) -> Hit {
    match code as u32 { HTMINBUTTON => Hit::Min, HTMAXBUTTON => Hit::Max, HTCLOSE => Hit::Close, _ => Hit::None }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let (taskbar_created, button_created, settings_changed) = MSGS.with(|m| m.get());
        match msg {
            WM_QUEUE => { drain_queue(hwnd); LRESULT(0) }
            WM_NCCALCSIZE if wp.0 != 0 => {
                // Keep Windows' left/right/bottom frame (resize borders, shadow); the caption is ours.
                let p = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let top = p.rgrc[0].top;
                let r = DefWindowProcW(hwnd, msg, wp, lp);
                if r.0 != 0 { return r; }
                p.rgrc[0].top = top;
                // maximized windows hang over the monitor edge by the frame: keep our title bar on screen
                if IsZoomed(hwnd).as_bool() && !CHROME.with(|c| c.get().0) { p.rgrc[0].top += frame_y(hwnd); }
                LRESULT(0)
            }
            WM_NCHITTEST => hit_test(hwnd, msg, wp, lp),
            WM_NCMOUSEMOVE => { with_app(|a| a.nc_hover(nc_hit(wp.0))); DefWindowProcW(hwnd, msg, wp, lp) }
            WM_NCMOUSELEAVE => { with_app(|a| a.nc_leave()); LRESULT(0) }
            // caption buttons are ours: no classic button tracking from DefWindowProc
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if nc_hit(wp.0) != Hit::None => { with_app(|a| a.nc_down(nc_hit(wp.0))); LRESULT(0) }
            WM_NCLBUTTONUP if nc_hit(wp.0) != Hit::None => { with_app(|a| a.nc_up(nc_hit(wp.0))); LRESULT(0) }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                if with_app(|a| a.paint()).is_none() { post(Ev::Layout); }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCACTIVATE if menu::is_open() && wp.0 == 0 => DefWindowProcW(hwnd, msg, WPARAM(1), lp),
            WM_SIZE => {
                if with_app(|a| a.on_size()).is_none() { post(Ev::Layout); }
                LRESULT(0)
            }
            WM_MOVE => { with_app(|a| a.on_move()); LRESULT(0) }
            WM_MOUSEMOVE => { let (x, y) = xy(lp); with_app(|a| a.mouse_move(x, y)); LRESULT(0) }
            WM_MOUSELEAVE => { with_app(|a| a.mouse_leave()); LRESULT(0) }
            // the second of two quick clicks arrives as a double click
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                if let Some(Some(p)) = with_app(|a| a.mouse_down(x, y)) { show_popup(hwnd, p); }
                LRESULT(0)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let repeat = (lp.0 >> 30) & 1 == 1;
                match events::shortcut(wp.0 as u32, repeat) {
                    Some(c) => { post(Ev::Cmd(c)); LRESULT(0) }
                    None => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_TIMER => { let id = wp.0; with_app(|a| a.on_timer(id)); LRESULT(0) }
            WM_SETFOCUS => { post(Ev::FocusPage); LRESULT(0) }
            WM_ACTIVATE => { post(Ev::WindowActive((wp.0 & 0xFFFF) != 0)); DefWindowProcW(hwnd, msg, wp, lp) }
            WM_DPICHANGED => {
                let dpi = (wp.0 & 0xFFFF) as u32;
                with_app(|a| a.set_dpi(dpi));
                let r = *(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                post(Ev::Layout);
                LRESULT(0)
            }
            WM_GETMINMAXINFO => {
                let mmi = &mut *(lp.0 as *mut MINMAXINFO);
                let (w, h) = with_app(|a| if a.is_fullscreen() { (0, 0) } else { a.min_size_px() }).unwrap_or_else(|| {
                    let s = GetDpiForWindow(hwnd).max(96) as i32;
                    (800 * s / 96, 520 * s / 96)
                });
                mmi.ptMinTrackSize = POINT { x: w, y: h };
                LRESULT(0)
            }
            notify::WM_TRAY => {
                match notify::tray_event(wp, lp) {
                    Some((true, _, _)) => { post(Ev::Menu(app::MENU_OPEN)); }
                    Some((false, x, y)) => show_popup(hwnd, Popup::TrayMenu { x, y, autostart: config::autostart_enabled(), muted: with_app(|a| a.muted()).unwrap_or(false) }),
                    None => {}
                }
                LRESULT(0)
            }
            WM_COPYDATA => {
                // Second launch: toast clicks (galaxylounge: URLs), or starting the app again.
                let cds = &*(lp.0 as *const COPYDATASTRUCT);
                if cds.dwData == COPYDATA_ARGS {
                    let args: Vec<String> = if !cds.lpData.is_null() && cds.cbData >= 2 {
                        let data = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                        String::from_utf16_lossy(data).split('\n').filter(|s| !s.is_empty()).map(String::from).collect()
                    } else { Vec::new() };
                    post(Ev::Args(args));
                }
                LRESULT(1)
            }
            WM_CLOSE => {
                if with_app(|a| a.close_request()).is_none() { post(Ev::Close); }
                LRESULT(0)
            }
            WM_QUERYENDSESSION => LRESULT(1),
            WM_ENDSESSION => { if wp.0 != 0 { with_app(|a| a.end_session()); } LRESULT(0) }
            WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
            m if m != 0 && m == taskbar_created => { with_app(|a| a.taskbar_created()); LRESULT(0) }
            m if m != 0 && m == button_created => { with_app(|a| a.taskbar_button_created()); LRESULT(0) }
            // Cosmos Settings' broadcast (SUITE.md "Settings change contract"): 0 = re-read everything.
            m if m != 0 && m == settings_changed => { if wp.0 == 0 { with_app(|a| a.reload_settings()); } LRESULT(0) }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// If Cosmos Lounge is already running (maybe hidden in the tray), hand it our arguments. False: we are
/// the only one, go on starting.
fn forward_to_running(args: &[String]) -> bool {
    unsafe {
        // up to 3 s: the other one may still be starting (no window yet) or just quitting (then we take over)
        for _ in 0..30 {
            let mutex = CreateMutexW(None, false, w!("GalaxyStudio.Lounge.SingleInstance"));
            if GetLastError() != ERROR_ALREADY_EXISTS { return false; } // ours: held until the process ends
            if let Ok(m) = mutex { let _ = CloseHandle(m); }
            if let Ok(hwnd) = FindWindowW(CLASS, None) {
                send_args(hwnd, args);
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
}

fn send_args(hwnd: HWND, args: &[String]) {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid); // so it may come to the front (toast clicks give us that right)
        let payload: Vec<u16> = args.join("\n").encode_utf16().collect();
        let cds = COPYDATASTRUCT { dwData: COPYDATA_ARGS, cbData: (payload.len() * 2) as u32, lpData: payload.as_ptr() as _ };
        // with a time limit: if the running one hangs, this process must not stay behind too
        SendMessageTimeoutW(hwnd, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, None);
    }
}

fn fatal(msg: &str) -> ! {
    let m = wide(msg);
    unsafe { MessageBoxW(None, PCWSTR(m.as_ptr()), w!("Cosmos Lounge"), MB_ICONERROR | MB_OK); }
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let check = args.iter().any(|a| a == check::FLAG || a == check::NOTIF_FLAG).then(check::Check::begin);
    if args.iter().any(|a| a == check::NOTIF_FLAG) { policy::use_own_page(); }
    let checking = check.is_some();
    if !checking {
        if forward_to_running(&args) { return; }
        // a button of a call that ended with Lounge
        if args.first().is_some_and(|a| a == call::FLAG) { call::remove(); return; }
        galaxy_update::app_start(util::APP, env!("CARGO_PKG_VERSION"));
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetCurrentProcessExplicitAppUserModelID(&windows::core::HSTRING::from(util::AUMID));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        MSGS.with(|m| m.set((
            RegisterWindowMessageW(w!("TaskbarCreated")),
            RegisterWindowMessageW(w!("TaskbarButtonCreated")),
            RegisterWindowMessageW(w!("GalaxyStudio.SettingsChanged")),
        )));
    }
    let mut cfg = config::load();
    if checking { cfg.close_to_tray = false; } // no tray icon either
    let perf = perf::enabled_by_args(&args);
    // Started by "Start with Windows": stay in the tray (or minimized when the tray is switched off).
    let background = args.iter().any(|a| a == "--background");

    let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
    let icon = |size: i32| unsafe {
        LoadImageW(Some(hinst.into()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).ok().map(|h| HICON(h.0))
    };
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: hinst.into(),
        hIcon: icon(32).unwrap_or_default(),
        hIconSm: icon(16).unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: unsafe { CreateSolidBrush(COLORREF(0)) },
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wc) } == 0 { fatal("Could not register the window class."); }

    let ws = galaxy_window_state::WindowState::load(util::APP);
    let hwnd = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE::default(), CLASS, w!("Cosmos Lounge"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, None, None, Some(hinst.into()), None)
    }.unwrap_or_else(|e| fatal(&format!("Could not create the window: {e}")));
    unsafe {
        // first start: a comfortable size for 13.3" 1080p at 125 %, centred on the work area
        let s = GetDpiForWindow(hwnd).max(96) as i32;
        let (w, h) = (1240 * s / 96, 780 * s / 96);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut mi);
        let wa = mi.rcWork;
        let (w, h) = (w.min(wa.right - wa.left), h.min(wa.bottom - wa.top));
        let _ = SetWindowPos(hwnd, None, wa.left + (wa.right - wa.left - w) / 2, wa.top + (wa.bottom - wa.top - h) / 2, w, h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        let set = |attr: i32, v: u32| { let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4); };
        set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE
        set(35, 0); // DWMWA_CAPTION_COLOR: black
        set(34, theme::colorref(theme::PAL.line)); // DWMWA_BORDER_COLOR
    }
    let maximized = ws.place_raw(hwnd.0 as isize, false); // still hidden: no jump on screen
    let show = !checking && (!background || !cfg.close_to_tray);

    let mut app = App::new(hwnd, ws, cfg, perf, show, maximized && background);
    if checking { app.start_check_timer(app::CHECK_LIMIT_MS); }
    app.check = check;
    APP.with(|a| *a.borrow_mut() = Some(app));
    events::set_target(hwnd);
    unsafe {
        if show {
            let _ = ShowWindow(hwnd, if background { SW_SHOWMINNOACTIVE } else if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        }
    }
    if let Err(e) = web::create_env(true) { web::post_start_error(e); }
    if !checking {
    notify::register(); // AUMID, toast-click protocol, Start-menu shortcut (cheap, idempotent)
    galaxy_update::mark_started_ok(util::APP); // window and WebView2 are up: this version starts fine
    }
    if args.iter().any(|a| a.starts_with(notify::PROTOCOL) || a == notify::TEST_FLAG) { post(Ev::Args(args)); }

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    shut_down();
}

/// Lets go of WebView2 and every other COM object here, on the UI thread, while COM still works. Left in
/// the thread-locals they would be released during process exit, after COM's own clean-up (that crashed in
/// combase.dll).
fn shut_down() {
    let app = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.take()));
    drop(app);
    events::close();
    // callbacks WebView2 has already queued for this thread are delivered and find nothing to do
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&msg); }
    }
}
