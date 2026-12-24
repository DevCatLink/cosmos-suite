//! Hidden helper window on the UI thread: tray icon + menu, the Ctrl+Alt+D hotkey, and the
//! single-instance hand-off (WM_COPYDATA from a second GalaxyDisplay.exe, e.g. Galaxy
//! Taskbar's quick action running `GalaxyDisplay.exe --toggle`).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT};
use crate::sys::ffi::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::state;

pub const CLASS: PCWSTR = w!("GalaxyStudio.Display.Msg");
const COPYDATA_ARGS: usize = 0x6A5_0D15;
const WM_TRAY: u32 = WM_APP + 1;
const HOTKEY_ID: i32 = 1;
const ID_OPEN: usize = 1;
const ID_TOGGLE: usize = 2;
const ID_PAIR: usize = 3;
const ID_QUIT: usize = 9;

static HWND_MSG: AtomicIsize = AtomicIsize::new(0);
static TASKBAR_CREATED: AtomicIsize = AtomicIsize::new(0);
pub static QUIT: AtomicBool = AtomicBool::new(false);
/// Open the pairing card when the window shows.
pub static WANT_PAIR: AtomicBool = AtomicBool::new(false);

fn hwnd() -> HWND { HWND(HWND_MSG.load(Ordering::Relaxed) as _) }

pub fn create() {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&wc);
        // a real (hidden) top-level window: message-only windows miss "TaskbarCreated" broadcasts
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Cosmos Display"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None) else { return };
        HWND_MSG.store(h.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")) as isize, Ordering::Relaxed);
        add_icon("Cosmos Display");
    }
    set_hotkey(state::lock().settings.hotkey);
}

/// Ctrl+Alt+D toggles streaming. Returns false if another app owns the combination.
pub fn set_hotkey(on: bool) -> bool {
    unsafe {
        let _ = UnregisterHotKey(Some(hwnd()), HOTKEY_ID);
        if !on { return true; }
        RegisterHotKey(Some(hwnd()), HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'D' as u32).is_ok()
    }
}

fn icon_data() -> NOTIFYICONDATAW {
    let mut d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd(), uID: 1, ..Default::default() };
    d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
    d.uCallbackMessage = WM_TRAY;
    d.hIcon = icon();
    d
}

/// Loaded once: every LoadImageW makes a new icon that nobody would free.
fn icon() -> HICON {
    static ICON: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    HICON(*ICON.get_or_init(|| unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let cx = GetSystemMetrics(SM_CXSMICON);
        LoadImageW(Some(hinst.into()), PCWSTR(1 as _), IMAGE_ICON, cx, cx, LR_DEFAULTCOLOR).map(|h| h.0 as isize).unwrap_or(0)
    }) as _)
}

fn set_tip_text(d: &mut NOTIFYICONDATAW, s: &str) {
    for (i, c) in s.encode_utf16().take(127).chain(Some(0)).enumerate() { d.szTip[i] = c; }
}

fn add_icon(tip: &str) {
    let mut d = icon_data();
    set_tip_text(&mut d, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &d);
        d.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

pub fn set_tip(s: &str) {
    if hwnd().is_invalid() { return; }
    let mut d = icon_data();
    d.uFlags = NIF_TIP | NIF_SHOWTIP;
    set_tip_text(&mut d, s);
    // not there: Explorer was still busy when it was added (right after signing in)
    if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool() { add_icon(s); }
}

pub fn remove() {
    let d = icon_data();
    unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &d); }
}

/// Forward our command line to the running instance. Returns true if one was found.
pub fn forward(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(CLASS, PCWSTR::null()) else { return false };
        if h.is_invalid() { return false; }
        let json = serde_json::to_vec(args).unwrap_or_default();
        let cds = COPYDATASTRUCT { dwData: COPYDATA_ARGS, cbData: json.len() as u32, lpData: json.as_ptr() as _ };
        let _ = crate::sys::ffi::AllowSetForegroundWindow(u32::MAX);
        SendMessageW(h, WM_COPYDATA, None, Some(LPARAM(&cds as *const _ as isize)));
        true
    }
}

/// Streaming start/stop blocks briefly (display mode changes): never on the UI thread.
pub fn toggle_async() { let _ = std::thread::Builder::new().name("toggle".into()).spawn(crate::net::session::toggle); }

fn menu() {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let (connected, streaming) = { let s = state::lock(); (s.tablet.is_some(), s.streaming.is_some()) };
        let add = |id: usize, text: &str, flags: MENU_ITEM_FLAGS| { let t = HSTRING::from(text); let _ = AppendMenuW(m, flags, id, &t); };
        add(ID_OPEN, "Open Cosmos Display", MF_STRING);
        add(ID_TOGGLE, if streaming { "Stop streaming\tCtrl+Alt+D" } else { "Start streaming\tCtrl+Alt+D" }, MF_STRING | if connected { MF_ENABLED } else { MF_GRAYED });
        add(ID_PAIR, "Pair a tablet…", MF_STRING);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        add(ID_QUIT, "Quit", MF_STRING);
        let _ = SetMenuDefaultItem(m, ID_OPEN as u32, 0);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd()); // so the menu closes when clicking elsewhere
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd(), None);
        let _ = DestroyMenu(m);
        match cmd.0 as usize {
            ID_OPEN => state::with(|s| s.show_window = true),
            ID_TOGGLE => toggle_async(),
            ID_PAIR => { WANT_PAIR.store(true, Ordering::Relaxed); state::with(|s| s.show_window = true); }
            ID_QUIT => { QUIT.store(true, Ordering::Relaxed); state::wake(); }
            _ => {}
        }
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => state::with(|s| s.show_window = true),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_ID => { toggle_async(); LRESULT(0) }
        WM_COPYDATA => {
            let cds = unsafe { &*(lp.0 as *const COPYDATASTRUCT) };
            if cds.dwData == COPYDATA_ARGS && !cds.lpData.is_null() {
                let bytes = unsafe { std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize) };
                if let Ok(args) = serde_json::from_slice::<Vec<String>>(bytes) { crate::handle_args(&args, true); }
            }
            LRESULT(1)
        }
        m if m as isize == TASKBAR_CREATED.load(Ordering::Relaxed) && m != 0 => { add_icon("Cosmos Display"); LRESULT(0) }
        _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
    }
}
