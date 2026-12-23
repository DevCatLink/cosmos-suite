//! The part that is always there: tray icon, focus events and the overlay windows. The reading and
//! checking happens on its own thread (watch.rs).

use std::cell::RefCell;
use std::sync::{Mutex, OnceLock};
use std::sync::mpsc::{Sender, channel};

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook};
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use super::config::{self, Config, SETTINGS_ID};
use super::overlay::{MenuItem, Overlay, register};
use super::watch::{self, Cmd, View};

const CLASS: PCWSTR = w!("GalaxyStudio.Write.Background");
const WM_VIEW: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const POINTER_TIMER: usize = 1;
const RESUME_TIMER: usize = 2;
const HOUR_MS: u32 = 3_600_000;

const M_OPEN: u32 = 1;
const M_PAUSE: u32 = 2;
const M_ON: u32 = 3;
const M_SKIP: u32 = 4;
const M_QUIT: u32 = 5;

static VIEW: Mutex<Option<View>> = Mutex::new(None);
static TX: OnceLock<Sender<Cmd>> = OnceLock::new();

struct State { overlay: Overlay, paused: bool, icon: HICON, changed: u32, taskbar: u32, hwnd: HWND }
thread_local! { static STATE: RefCell<Option<State>> = const { RefCell::new(None) }; }

fn send(c: Cmd) { if let Some(t) = TX.get() { let _ = t.send(c); } }

pub fn running() -> Option<HWND> { unsafe { FindWindowW(CLASS, None) }.ok().filter(|h| !h.is_invalid()) }

pub fn quit_running() { if let Some(h) = running() { unsafe { let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)); } } }

/// Starts the background part if it isn't there (called by the window).
pub fn ensure() {
    if running().is_none() { let _ = std::process::Command::new(config::exe()).arg("--background").spawn(); }
}

pub fn run() {
    let _one = unsafe {
        let m = CreateMutexW(None, true, w!("Local\\GalaxyStudio.Write.Background"));
        if GetLastError() == ERROR_ALREADY_EXISTS { return; }
        m
    };
    galaxy_update::app_start(config::APP, env!("CARGO_PKG_VERSION"));
    let mut cfg = Config::load();
    if !cfg.installed {
        config::set_autostart(true);
        cfg = Config::edit(|c| c.installed = true);
    }
    unsafe {
        let _ = SetCurrentProcessExplicitAppUserModelID(w!("GalaxyStudio.Write"));
        let inst = GetModuleHandleW(None).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: CLASS, ..Default::default() });
        register(Some(proc));
        // a normal (never shown) top-level window: broadcasts and Cosmos Update must reach it
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Cosmos Write"), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None) else { return };
        let size = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem());
        let icon = LoadImageW(Some(inst.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default();

        let (tx, rx) = channel();
        let _ = TX.set(tx.clone());
        STATE.with_borrow_mut(|s| *s = Some(State { overlay: Overlay::new(tx), paused: false, icon, hwnd, changed: config::changed_message(), taskbar: RegisterWindowMessageW(w!("TaskbarCreated")) }));
        tray(NIM_ADD, cfg.enabled);
        let to = hwnd.0 as isize;
        let worker = std::thread::spawn(move || watch::run(rx, move |v| {
            *VIEW.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
            let _ = PostMessageW(Some(HWND(to as _)), WM_VIEW, WPARAM(0), LPARAM(0));
        }));
        for (a, b) in [(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND), (EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS), (EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZEEND)] {
            SetWinEventHook(a, b, None, Some(event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        }
        galaxy_update::mark_started_ok(config::APP);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
        tray(NIM_DELETE, false);
        send(Cmd::Quit);
        let _ = worker.join(); // stops the engine process
        STATE.with_borrow_mut(|s| *s = None);
    }
}

unsafe extern "system" fn event(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) { send(Cmd::Focus); }

fn tray(op: NOTIFY_ICON_MESSAGE, on: bool) {
    STATE.with_borrow(|s| {
        let Some(s) = s else { return };
        let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: s.hwnd, uID: 1, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: WM_TRAY, hIcon: s.icon, ..Default::default() };
        let tip = if s.paused { "Cosmos Write: paused" } else if on { "Cosmos Write" } else { "Cosmos Write: off" };
        for (a, b) in d.szTip.iter_mut().zip(tip.encode_utf16()) { *a = b; }
        unsafe {
            let _ = Shell_NotifyIconW(op, &d);
            if op == NIM_ADD { d.Anonymous.uVersion = NOTIFYICON_VERSION_4; let _ = Shell_NotifyIconW(NIM_SETVERSION, &d); }
        }
    });
}

fn open_window() { let _ = std::process::Command::new(config::exe()).spawn(); }

fn pause(p: bool) {
    let hwnd = STATE.with_borrow_mut(|s| s.as_mut().map(|s| { s.paused = p; s.hwnd }));
    unsafe { if p { SetTimer(hwnd, RESUME_TIMER, HOUR_MS, None); } else { let _ = KillTimer(hwnd, RESUME_TIMER); } }
    send(Cmd::Pause(p));
    tray(NIM_MODIFY, Config::load().enabled);
}

fn choose(id: u32) {
    match id {
        M_OPEN => open_window(),
        M_PAUSE => pause(true),
        M_ON => { if !Config::load().enabled { Config::edit(|c| c.enabled = true); } pause(false); }
        M_SKIP => {
            let app = STATE.with_borrow(|s| s.as_ref().map(|s| s.overlay.app().to_string())).unwrap_or_default();
            if !app.is_empty() { Config::edit(|c| if !c.excludes(&app) { c.excluded.push(app) }); }
        }
        M_QUIT => quit_running(),
        _ => {}
    }
}

fn menu(at: POINT) {
    let on = Config::load().enabled;
    STATE.with_borrow_mut(|s| {
        let Some(s) = s else { return };
        let mut v = vec![MenuItem { id: M_OPEN, icon: "\u{E8A7}", label: "Open Cosmos Write".into() }];
        v.push(if s.paused || !on { MenuItem { id: M_ON, icon: "\u{E768}", label: "Switch on".into() } } else { MenuItem { id: M_PAUSE, icon: "\u{E769}", label: "Pause for an hour".into() } });
        let app = s.overlay.app().trim_end_matches(".exe").to_string();
        if !app.is_empty() { v.push(MenuItem { id: M_SKIP, icon: "\u{E711}", label: format!("Don't check in {app}") }); }
        v.push(MenuItem { id: M_QUIT, icon: "\u{E7E8}", label: "Quit".into() });
        s.overlay.open_menu(at, v);
    });
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // drawing can send messages back to these windows while the state is in use: those get the default
    let handled = STATE.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return None };
        let s = s.as_mut()?;
        if h != s.hwnd {
            let (r, pick) = s.overlay.message(h, m, w, l);
            if s.overlay.card_open() { unsafe { SetTimer(Some(s.hwnd), POINTER_TIMER, 125, None); } }
            return r.map(|r| (r, pick));
        }
        match m {
            WM_VIEW => {
                let v = VIEW.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(v) = v { s.overlay.update(v); if s.overlay.card_open() { unsafe { SetTimer(Some(h), POINTER_TIMER, 125, None); } } }
                Some((LRESULT(0), None))
            }
            WM_TIMER if w.0 == POINTER_TIMER => {
                if !s.overlay.watch_pointer() { unsafe { let _ = KillTimer(Some(h), POINTER_TIMER); } }
                Some((LRESULT(0), None))
            }
            _ => None,
        }
    });
    if let Some((r, pick)) = handled { if let Some(id) = pick { choose(id); } return r; }
    let mine = STATE.with(|s| s.try_borrow().ok().and_then(|s| s.as_ref().map(|s| (s.hwnd, s.changed, s.taskbar))));
    match (m, mine) {
        (_, Some((hwnd, ..))) if h != hwnd => {}
        (WM_TIMER, _) if w.0 == RESUME_TIMER => { pause(false); return LRESULT(0); }
        (WM_TRAY, _) => {
            match l.0 as u32 & 0xffff {
                NIN_SELECT => open_window(),
                WM_CONTEXTMENU => menu(POINT { x: (w.0 & 0xffff) as i16 as i32, y: (w.0 >> 16 & 0xffff) as i16 as i32 }),
                _ => {}
            }
            return LRESULT(0);
        }
        (WM_CLOSE | WM_ENDSESSION, _) if m == WM_CLOSE || w.0 != 0 => { unsafe { PostQuitMessage(0); } return LRESULT(0); }
        (_, Some((_, changed, _))) if m == changed => {
            if w.0 == 0 || w.0 == SETTINGS_ID { send(Cmd::Settings); tray(NIM_MODIFY, Config::load().enabled); }
            return LRESULT(0);
        }
        (_, Some((_, _, taskbar))) if m == taskbar => { tray(NIM_ADD, Config::load().enabled); return LRESULT(0); }
        _ => {}
    }
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// A start-up error of the window.
pub fn message(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Cosmos Write"), MB_ICONERROR); }
}
