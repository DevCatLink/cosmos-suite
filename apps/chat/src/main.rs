//! Cosmos AI — claude.ai in tabs, each tab signed in to the account you pick (Cosmos Suite).
//! Pure Win32 + Direct2D window with WebView2 pages. Native ARM64 for the laptops.
#![windows_subsystem = "windows"]

mod agent;
mod app;
/// The parts of the writing helper that the local AI uses too.
mod assist {
    #[allow(dead_code)]
    pub mod engine;
    #[allow(dead_code)]
    pub mod model;
    #[allow(dead_code)]
    pub mod npu;
    #[allow(dead_code)]
    pub mod tasks;
}
mod config;
#[path = "../../common/webview/draw.rs"]
mod draw;
mod events;
mod helper;
#[allow(dead_code)] mod local; // sharing itself runs in the helper
mod memory;
#[path = "../../common/webview/menu.rs"]
mod menu;
mod perf;
mod policy;
mod settings_page;
mod strip;
mod theme;
mod trade;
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
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use app::{App, Popup};
use events::{Ev, WM_QUEUE, post};
use theme::{Backdrop, Theme};
use util::wide;

const WM_MOUSELEAVE: u32 = 0x02A3;
const CLASS: PCWSTR = helper::MAIN;
/// Posted by the App: show the main window and bring it to the front.
pub const WM_FRONT: u32 = WM_APP + 4;
/// The argument that opens the small window of the local AI.
pub const ASK: &str = "--ask";
/// A button of the Now Bar; unlike the arguments it doesn't bring the window to the front by itself.
const COPYDATA_LIVE: usize = 0x4743_4C56; // "GCLV"

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the App unless it is already in use further up the stack (re-entrant window message).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut g| g.as_mut().map(f)))
}

/// Title bar: true black (or Mica/Acrylic when the suite theme asks for it), dark caption buttons.
pub fn apply_window_theme(hwnd: HWND, t: Theme) {
    let set = |attr: i32, v: u32| unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(attr), &v as *const u32 as _, 4);
    };
    set(20, 1); // DWMWA_USE_IMMERSIVE_DARK_MODE
    let p = t.pal();
    let colorref = |c: u32| ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF);
    match t.backdrop {
        Backdrop::Solid => {
            set(38, 1); // DWMWA_SYSTEMBACKDROP_TYPE = none
            set(35, colorref(p.bg)); // DWMWA_CAPTION_COLOR
            set(34, colorref(p.line)); // DWMWA_BORDER_COLOR
        }
        b => {
            set(35, 0xFFFF_FFFF); // default caption: lets the backdrop show through the title bar
            set(34, 0xFFFF_FFFF);
            set(38, if b == Backdrop::Mica { 2 } else { 3 });
        }
    }
    set(36, colorref(p.text)); // DWMWA_TEXT_COLOR
}

/// Menus run their own modal loop, so they are shown here with the App not borrowed.
fn show_popup(hwnd: HWND, p: Popup) {
    unsafe {
        match p {
            Popup::Error(msg) => {
                let m = wide(&msg);
                MessageBoxW(Some(hwnd), PCWSTR(m.as_ptr()), w!("Cosmos AI"), MB_ICONERROR | MB_OK);
            }
            Popup::AccountMenu { x, y } | Popup::TabMenu { x, y, .. } => {
                use menu::Item;
                let tab = if let Popup::TabMenu { tab, .. } = p { Some(tab) } else { None };
                let Some((accounts, own, ntabs, pal)) = with_app(|a| (a.menu_accounts(), tab.and_then(|t| a.tab_account_index(t)), a.tabs.len(), *a.theme.pal())) else { return };
                let mut items = Vec::new();
                match tab {
                    None => {
                        items.push(Item::header("New tab in"));
                        for (i, (name, color)) in accounts.iter().enumerate() { items.push(Item::account(100 + i as u32, *color, name.clone())); }
                        items.push(Item::sep());
                        items.push(Item::new(200, "\u{E716}", "Add or manage accounts"));
                    }
                    Some(_) => {
                        items.push(Item::new(300, "\u{E72C}", "Reload").key("Ctrl+R"));
                        items.push(Item::new(301, "\u{E8C8}", "Duplicate"));
                        items.push(Item::new(302, "\u{E71B}", "Copy link").key("Ctrl+L"));
                        items.push(Item::new(303, "\u{E90C}", "Show in split view"));
                        if accounts.len() > 1 {
                            items.push(Item::sep());
                            items.push(Item::header("Open in another account"));
                            for (i, (name, color)) in accounts.iter().enumerate() {
                                if Some(i) != own { items.push(Item::account(400 + i as u32, *color, name.clone())); }
                            }
                        }
                        items.push(Item::sep());
                        items.push(Item::new(304, "\u{E711}", "Close tab").key("Ctrl+W"));
                        if ntabs > 1 { items.push(Item::new(305, "\u{E8BB}", "Close other tabs")); }
                    }
                }
                if let Some(id) = menu::track(hwnd, x, y, items, pal) { post(Ev::Menu { id, tab }); }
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

fn bring_to_front(hwnd: HWND) {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            // started by the Copilot key for the small window only: now the main window is wanted too
            let Some((maximized, args)) = with_app(|a| a.appear()).flatten() else { return };
            let _ = ShowWindow(hwnd, if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
            start_web(&args);
            with_app(|a| a.on_size(false));
        }
        if IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_RESTORE); }
        let _ = SetForegroundWindow(hwnd);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_QUEUE => { drain_queue(hwnd); LRESULT(0) }
            agent::WM_AGENT => { if with_app(|a| a.agent_news()).is_none() { post(Ev::AgentNews); } LRESULT(0) }
            agent::panel::WM_PRESS => { if let Some(p) = agent::panel::Press::from(wp, lp) { post(Ev::AgentPress(p)); } LRESULT(0) }
            WM_FRONT => { bring_to_front(hwnd); LRESULT(0) }
            helper::WM_FREE => { with_app(|a| a.agent_free()); LRESULT(0) }
            helper::WM_SYNCED => { if with_app(|a| a.side_synced()).is_none() { post(Ev::Synced); } LRESULT(0) }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                if with_app(|a| a.paint()).is_none() { post(Ev::Layout); }
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            // while our menu has the focus, the caption keeps looking active (like a real menu)
            WM_NCACTIVATE if menu::is_open() && wp.0 == 0 => DefWindowProcW(hwnd, msg, WPARAM(1), lp),
            WM_SIZE => {
                let minimized = wp.0 as u32 == SIZE_MINIMIZED;
                if with_app(|a| { a.ws.changed(); a.on_size(minimized) }).is_none() { post(Ev::Layout); }
                LRESULT(0)
            }
            WM_MOVE => { with_app(|a| { a.ws.changed(); a.parent_moved() }); LRESULT(0) }
            WM_MOUSEMOVE => { let (x, y) = xy(lp); with_app(|a| a.mouse_move(x, y)); LRESULT(0) }
            WM_MOUSELEAVE => { with_app(|a| a.mouse_leave()); LRESULT(0) }
            WM_LBUTTONDOWN => {
                let (x, y) = xy(lp);
                if let Some(Some(p)) = with_app(|a| a.mouse_down(x, y)) { show_popup(hwnd, p); }
                LRESULT(0)
            }
            WM_LBUTTONUP => { with_app(|a| a.mouse_up()); LRESULT(0) }
            WM_LBUTTONDBLCLK => {
                let (x, y) = xy(lp);
                if let Some(Some(p)) = with_app(|a| a.double_click(x, y)) { show_popup(hwnd, p); }
                LRESULT(0)
            }
            WM_MBUTTONUP => { let (x, y) = xy(lp); with_app(|a| a.middle_up(x, y)); LRESULT(0) }
            WM_MOUSEWHEEL => {
                let (x, y) = xy(lp); // screen coordinates, unlike the other mouse messages
                let mut p = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut p);
                let delta = ((wp.0 >> 16) & 0xFFFF) as i16 as i32;
                with_app(|a| a.wheel(p.x, p.y, delta));
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let (x, y) = xy(lp);
                if let Some(Some(p)) = with_app(|a| a.right_up(x, y)) { show_popup(hwnd, p); }
                LRESULT(0)
            }
            WM_SETCURSOR if (lp.0 & 0xFFFF) as u32 == HTCLIENT => {
                let we = with_app(|a| a.wants_sizewe()).unwrap_or(false);
                if let Ok(c) = LoadCursorW(None, if we { IDC_SIZEWE } else { IDC_ARROW }) { SetCursor(Some(c)); }
                LRESULT(1)
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let repeat = (lp.0 >> 30) & 1 == 1;
                match events::shortcut(wp.0 as u32, repeat) {
                    Some(c) => { post(Ev::Cmd(c)); LRESULT(0) }
                    None => DefWindowProcW(hwnd, msg, wp, lp),
                }
            }
            WM_TIMER => { let id = wp.0; if with_app(|a| a.on_timer(id)).is_none() { /* busy: the timer fires again */ } LRESULT(0) }
            WM_SETFOCUS => { post(Ev::FocusPage); LRESULT(0) }
            WM_ACTIVATE => { post(Ev::WindowActive((wp.0 & 0xFFFF) != 0)); DefWindowProcW(hwnd, msg, wp, lp) }
            WM_ACTIVATEAPP => {
                // Another Cosmos app may have changed the shared theme while we were in the background.
                if wp.0 != 0 { post(Ev::ThemeCheck); }
                LRESULT(0)
            }
            WM_CAPTURECHANGED => { post(Ev::CaptureLost); LRESULT(0) }
            WM_POWERBROADCAST => { post(Ev::Layout); LRESULT(1) } // battery saver may have changed: re-arm sleeping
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
                let s = GetDpiForWindow(hwnd).max(96) as i32;
                mmi.ptMinTrackSize = POINT { x: 520 * s / 96, y: 380 * s / 96 };
                LRESULT(0)
            }
            WM_COPYDATA => {
                // Second launch (e.g. Cosmos Select's "Ask in Cosmos AI": GalaxyChat.exe --new-tab).
                let cds = &*(lp.0 as *const COPYDATASTRUCT);
                if cds.dwData == helper::COPYDATA_ARGS {
                    if cds.lpData.is_null() || cds.cbData < 2 { bring_to_front(hwnd); } else {
                        let data = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                        let args: Vec<String> = String::from_utf16_lossy(data).split('\n').filter(|s| !s.is_empty()).map(String::from).collect();
                        if !args.iter().any(|a| a == ASK) { bring_to_front(hwnd); }
                        post(Ev::Args(args));
                    }
                }
                if cds.dwData == COPYDATA_LIVE && !cds.lpData.is_null() {
                    let data = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    match String::from_utf16_lossy(data).as_str() {
                        "open" => post(Ev::AgentPress(agent::panel::Press::Open)),
                        "stop" => post(Ev::AgentPress(agent::panel::Press::Stop)),
                        // an update wants to replace the program: without a window there is nothing the user could close
                        "leave" => { with_app(|a| a.leave_when_idle(true)); }
                        _ => {}
                    }
                }
                LRESULT(1)
            }
            WM_CLOSE => {
                with_app(|a| a.shutdown());
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            // Windows shuts down or signs out: there is no WM_CLOSE, so save what the timer hasn't yet
            WM_ENDSESSION => { if wp.0 != 0 { with_app(|a| a.save_now()); } LRESULT(0) }
            WM_DESTROY => { PostQuitMessage(0); LRESULT(0) }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

const VERSION: PCWSTR = w!("Cosmos.Version");
/// Another version whose window is hidden and which isn't in the middle of a task.
fn outdated(h: HWND) -> bool {
    unsafe { GetPropW(h, VERSION).0 as usize != helper::version_number() && !IsWindowVisible(h).as_bool() && !util::suite_dir().join("live").join("Chat.json").exists() }
}

/// If Cosmos AI is already running, hand it our arguments and bring it to the front. False: we are the
/// only one, go on starting.
fn forward_to_running(args: &[String]) -> bool {
    // an update may have left an older version waiting out of sight for the Copilot key: that one makes room
    let mut old = false;
    unsafe {
        // up to 3 s: the other one may still be starting (no window yet) or just quitting (then we take over)
        for i in 0..60 {
            let mutex = CreateMutexW(None, false, w!("GalaxyStudio.Chat.SingleInstance"));
            if GetLastError() != ERROR_ALREADY_EXISTS { return false; } // ours: held until the process ends
            if let Ok(m) = mutex { let _ = CloseHandle(m); }
            let there = FindWindowW(CLASS, None);
            if let Ok(h) = there && !old && outdated(h) { old = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok(); }
            if there.is_err() && !old && i >= 30 { break; }
            if there.is_ok() && (!old || i >= 50) {
                helper::hand_over(helper::COPYDATA_ARGS, &args.join("\n"));
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        true
    }
}

/// `--live-action chat-agent open|stop` from the Now Bar (and `leave` from an update): for the running Cosmos AI, never a reason to start it.
fn live_action(args: &[String]) {
    let [id, action, ..] = args else { return };
    if id != agent::nowbar::ID { return; }
    if unsafe { FindWindowW(CLASS, None) }.is_ok() { helper::hand_over(COPYDATA_LIVE, action); } else { agent::nowbar::remove(); }
}

fn start_web(args: &str) {
    if let Err(e) = web::create_env(1, args) {
        fatal(&format!("Cosmos AI could not start Microsoft Edge WebView2 (it is part of Windows 11).\n\nDetails: {e}"));
    }
}

fn fatal(msg: &str) -> ! {
    let m = wide(msg);
    unsafe { MessageBoxW(None, PCWSTR(m.as_ptr()), w!("Cosmos AI"), MB_ICONERROR | MB_OK); }
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "--live-action") { return live_action(&args[1..]); }
    if forward_to_running(&args) { return; }
    galaxy_update::app_start("Chat", env!("CARGO_PKG_VERSION"));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Chat"));
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let st = config::load();
    let theme = theme::load_suite();
    let perf = perf::enabled_by_args(&args);
    // the Copilot key wants the small window: the main window stays away, and the browser engine too
    let ask_only = args.iter().any(|a| a == ASK);
    let minimized = args.iter().any(|a| a == "--minimized") || ask_only;
    let wants_tab = args.iter().any(|a| a == "--new-tab" || a.starts_with("https://"));

    let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
    let icon = |size: i32| unsafe {
        LoadImageW(Some(hinst.into()), PCWSTR(std::ptr::without_provenance(1)), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).ok().map(|h| HICON(h.0))
    };
    let bg = theme.pal().bg;
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        hInstance: hinst.into(),
        hIcon: icon(32).unwrap_or_default(),
        hIconSm: icon(16).unwrap_or_default(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        hbrBackground: unsafe { CreateSolidBrush(COLORREF(((bg & 0xFF) << 16) | (bg & 0xFF00) | ((bg >> 16) & 0xFF))) },
        lpszClassName: CLASS,
        ..Default::default()
    };
    if unsafe { RegisterClassExW(&wc) } == 0 { fatal("Could not register the window class."); }

    // Where it was left (window.json, apps/common/window_state); first start after the update: the older
    // position from state.json if it is still on a monitor; otherwise a comfortable default for 13.3" 1080p.
    let ws = galaxy_window_state::WindowState::load("Chat");
    let (mut x, mut y, mut w, mut h) = (CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT);
    let mut maximized = false;
    if let Some(p) = st.window.filter(|_| !ws.has_saved()) {
        let r = RECT { left: p.x, top: p.y, right: p.x + p.w, bottom: p.y + p.h };
        if p.w > 200 && p.h > 200 && !unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) }.is_invalid() {
            (x, y, w, h) = (p.x, p.y, p.w, p.h);
            maximized = p.maximized;
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(WINDOW_EX_STYLE::default(), CLASS, w!("Cosmos AI"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            x, y, w, h, None, None, Some(hinst.into()), None)
    }.unwrap_or_else(|e| fatal(&format!("Could not create the window: {e}")));
    if w == CW_USEDEFAULT {
        let s = unsafe { GetDpiForWindow(hwnd) }.max(96) as i32;
        unsafe { let _ = SetWindowPos(hwnd, None, 0, 0, 1180 * s / 96, 760 * s / 96, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); }
    }
    unsafe { let _ = SetPropW(hwnd, VERSION, Some(HANDLE(std::ptr::without_provenance_mut(helper::version_number())))); }
    let maximized = ws.place_raw(hwnd.0 as isize, maximized); // still hidden: no jump on screen
    apply_window_theme(hwnd, theme);

    let mut app = App::new(hwnd, ws, st, theme, perf, minimized, !wants_tab);
    if ask_only { app.hidden = Some(maximized); }
    APP.with(|a| *a.borrow_mut() = Some(app));
    events::set_target(hwnd);
    if !ask_only { unsafe {
        let _ = ShowWindow(hwnd, if minimized { SW_SHOWMINNOACTIVE } else if maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
    } }
    let args0 = APP.with(|a| a.borrow().as_ref().map(|a| a.wanted_engine_args()).unwrap_or_default());
    APP.with(|a| if let Some(a) = a.borrow_mut().as_mut() { a.engine_args = args0.clone(); });
    if !ask_only { start_web(&args0); }
    if wants_tab || args.iter().any(|a| a == "--agent" || a == ASK) { post(Ev::Args(args)); }
    galaxy_update::mark_started_ok("Chat"); // window and WebView2 are up: this version starts fine
    helper::check_at_start();

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // Release WebView2 and Direct2D here. Left to the thread-local's destructor, that happens while Windows
    // is already tearing the process down: it can hang there, and the next start then finds "a running app".
    let app = APP.with(|a| a.borrow_mut().take());
    drop(app);
}
