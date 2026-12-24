//! Hidden helper window on the UI thread: tray icon + menu, single-instance hand-off
//! (WM_COPYDATA from a second GalaxyShare.exe, e.g. Explorer's "Send with Cosmos Share" for each
//! selected file), and clipboard change notifications (WM_CLIPBOARDUPDATE, no polling).

use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::{AddClipboardFormatListener, COPYDATASTRUCT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::hub;

pub const CLASS: PCWSTR = w!("GalaxyStudio.Share.Msg");
pub const COPYDATA_ARGS: usize = 0x6A5_0001;
const WM_TRAY: u32 = WM_APP + 1;
// tray callback events (NOTIFYICON_VERSION_4)
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;
const ID_OPEN: usize = 1;
const ID_VISIBLE: usize = 2;
const ID_SEND: usize = 3;
const ID_PAIR: usize = 4;
const ID_QUIT: usize = 9;

static HWND_MSG: AtomicIsize = AtomicIsize::new(0);
/// Tray icon shown (standalone); hosted builds keep only the hidden helper window.
static ICON: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicIsize = AtomicIsize::new(0);
pub static QUIT: AtomicBool = AtomicBool::new(false);
/// Open the Settings → pair screen when the window shows.
pub static WANT_PAIR: AtomicBool = AtomicBool::new(false);

fn hwnd() -> HWND { HWND(HWND_MSG.load(Ordering::Relaxed) as _) }

/// Hidden helper window (always) and the tray icon (`with_icon`: standalone only).
pub fn create(with_icon: bool) {
    ICON.store(with_icon, Ordering::Relaxed);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&wc);
        // a real (hidden) top-level window: message-only windows miss "TaskbarCreated" broadcasts
        let Ok(h) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, w!("Cosmos Share"), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None) else { return };
        HWND_MSG.store(h.0 as isize, Ordering::Relaxed);
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")) as isize, Ordering::Relaxed);
        let _ = AddClipboardFormatListener(h);
        if with_icon { add_icon("Cosmos Share"); }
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
        d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
    }
}

/// Tooltip, e.g. "Cosmos Share · Galaxy Z Fold6 · 81 %".
pub fn set_tip(s: &str) {
    if hwnd().is_invalid() || !ICON.load(Ordering::Relaxed) { return; }
    let mut d = icon_data();
    d.uFlags = NIF_TIP | NIF_SHOWTIP;
    set_tip_text(&mut d, s);
    // not there: Explorer was still busy when it was added (right after signing in)
    if !unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) }.as_bool() { add_icon(s); }
}

pub fn remove() {
    if !ICON.load(Ordering::Relaxed) { return; }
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
        // let the running instance come to the foreground
        let _ = AllowSetForegroundWindow(u32::MAX);
        SendMessageW(h, WM_COPYDATA, None, Some(LPARAM(&cds as *const _ as isize)));
        true
    }
}

fn menu() {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let visible = hub::lock().settings.visible;
        let add = |id: usize, text: &str, flags: MENU_ITEM_FLAGS| { let t = HSTRING::from(text); let _ = AppendMenuW(m, flags, id, &t); };
        add(ID_OPEN, "Open Cosmos Share", MF_STRING);
        add(ID_VISIBLE, "Visible to nearby phones", MF_STRING | if visible { MF_CHECKED } else { MF_UNCHECKED });
        add(ID_SEND, "Send files…", MF_STRING);
        add(ID_PAIR, "Pair a phone…", MF_STRING);
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        add(ID_QUIT, "Quit", MF_STRING);
        let _ = SetMenuDefaultItem(m, ID_OPEN as u32, 0);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd()); // required so the menu closes when clicking elsewhere
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, pt.x, pt.y, None, hwnd(), None);
        let _ = DestroyMenu(m);
        match cmd.0 as usize {
            ID_OPEN => hub::with(|s| s.show_window = true),
            ID_VISIBLE => crate::set_visible(!visible),
            ID_SEND => {
                let files = crate::sys::picker::pick_files(None);
                if !files.is_empty() { hub::with(|s| { s.pending_send = files; s.open_page = Some(crate::OpenPage::Home); s.show_window = true; }); }
            }
            ID_PAIR => { WANT_PAIR.store(true, Ordering::Relaxed); hub::with(|s| { s.open_page = Some(crate::OpenPage::Phone); s.show_window = true; }); }
            ID_QUIT => { QUIT.store(true, Ordering::Relaxed); hub::wake(); }
            _ => {}
        }
    }
}

unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT { unsafe {
    match msg {
        WM_TRAY => {
            match (lp.0 & 0xFFFF) as u32 {
                WM_LBUTTONUP | NIN_SELECT | NIN_KEYSELECT => hub::with(|s| s.show_window = true),
                WM_RBUTTONUP | WM_CONTEXTMENU => menu(),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COPYDATA => {
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            if cds.dwData == COPYDATA_ARGS && !cds.lpData.is_null() {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(args) = serde_json::from_slice::<Vec<String>>(bytes) { crate::handle_args(&args, true); }
            }
            LRESULT(1)
        }
        WM_CLIPBOARDUPDATE => { crate::link::on_clipboard_change(); LRESULT(0) }
        m if m as isize == TASKBAR_CREATED.load(Ordering::Relaxed) && m != 0 => { if ICON.load(Ordering::Relaxed) { add_icon("Cosmos Share"); } LRESULT(0) }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
} }
