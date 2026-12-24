//! The tray icon (while music goes on with the window closed), and the window subclass that receives its
//! clicks and the command lines a second start hands over (WM_COPYDATA).

use std::sync::Mutex;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};

/// "GMUS"
const COPYDATA_ID: usize = 0x474D_5553;
pub const WM_TRAY: u32 = WM_APP + 7;
const TRAY_ID: u32 = 1;

/// Things the subclass proc received; drained by the UI thread.
/// The tray menu is our own One UI menu inside the window (no Win32 popup menus in the suite).
pub enum Incoming { Args(Vec<String>), Show, TrayMenu }

pub static INCOMING: Mutex<Vec<Incoming>> = Mutex::new(Vec::new());
/// Wakes the event loop after something was queued in INCOMING.
pub static WAKE: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);
/// Wake the event loop from any thread or callback.
pub fn wake() { if let Some(w) = WAKE.lock().unwrap().as_ref() { w(); } }
static TASKBAR_CREATED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn push(i: Incoming) {
    INCOMING.lock().unwrap().push(i);
    wake();
}

/// Subclass the winit window to receive tray callbacks and forwarded command lines.
pub fn install(hwnd: HWND) {
    unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(windows::core::w!("TaskbarCreated")), std::sync::atomic::Ordering::Relaxed);
        let _ = SetWindowSubclass(hwnd, Some(subclass), 1, 0);
    }
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => {
                let cds = &*(lp.0 as *const windows::Win32::System::DataExchange::COPYDATASTRUCT);
                if cds.dwData == COPYDATA_ID && !cds.lpData.is_null() {
                    let units = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                    let s = String::from_utf16_lossy(units);
                    push(Incoming::Args(s.split('\0').filter(|x| !x.is_empty()).map(String::from).collect()));
                    return LRESULT(1);
                }
            }
            WM_TRAY => {
                match (lp.0 & 0xFFFF) as u32 {
                    WM_LBUTTONUP | NIN_SELECT | 0x401 /* NIN_KEYSELECT */ => push(Incoming::Show),
                    WM_RBUTTONUP | WM_CONTEXTMENU => push(Incoming::TrayMenu),
                    _ => {}
                }
                return LRESULT(0);
            }
            m if m != 0 && m == TASKBAR_CREATED.load(std::sync::atomic::Ordering::Relaxed) => {
                // Explorer restarted: the tray icon is gone, add it again
                TRAY.lock().unwrap().added = false;
                wake();
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

// ---------------------------------------------------------------- tray icon

struct Tray { added: bool, tip: String }
static TRAY: Mutex<Tray> = Mutex::new(Tray { added: false, tip: String::new() });

/// Loaded once: every LoadImageW makes a new icon that nobody would free.
fn app_icon() -> HICON {
    static ICON: std::sync::OnceLock<isize> = std::sync::OnceLock::new();
    HICON(*ICON.get_or_init(|| unsafe {
        let inst = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        LoadImageW(Some(inst.into()), PCWSTR(1 as _), IMAGE_ICON, 32, 32, LR_DEFAULTCOLOR).map(|h| h.0 as isize).unwrap_or(0)
    }) as _)
}

fn fill_tip(nid: &mut NOTIFYICONDATAW, tip: &str) {
    for (i, u) in tip.encode_utf16().take(nid.szTip.len() - 1).enumerate() { nid.szTip[i] = u; }
}

/// Show/update the tray icon (or remove it when `show` is false).
pub fn tray(hwnd: HWND, show: bool, tip: &str) {
    let mut t = TRAY.lock().unwrap();
    let mut nid = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: TRAY_ID, ..Default::default() };
    unsafe {
        if !show {
            if t.added { let _ = Shell_NotifyIconW(NIM_DELETE, &nid); t.added = false; }
            return;
        }
        if t.added && t.tip == tip { return; }
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        nid.uCallbackMessage = WM_TRAY;
        nid.hIcon = app_icon();
        fill_tip(&mut nid, tip);
        if t.added {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        } else {
            // fails while Explorer is still starting; TaskbarCreated brings us back here
            if !Shell_NotifyIconW(NIM_ADD, &nid).as_bool() { return; }
            nid.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            let _ = Shell_NotifyIconW(NIM_SETVERSION, &nid);
            t.added = true;
        }
        t.tip = tip.to_string();
    }
}

pub fn tray_needs_readd() -> bool { !TRAY.lock().unwrap().added }

/// Send our command line to the running instance (single instance). true = delivered.
pub fn forward_to_running(args: &[String]) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(&HSTRING::from(crate::sys::AUMID), PCWSTR::null()) else { return false };
        if h.0.is_null() { return false; }
        let joined: Vec<u16> = args.join("\0").encode_utf16().chain(Some(0)).collect();
        let cds = windows::Win32::System::DataExchange::COPYDATASTRUCT { dwData: COPYDATA_ID, cbData: (joined.len() * 2) as u32, lpData: joined.as_ptr() as _ };
        // let the running instance take the foreground
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        // a running instance that hangs must not hang this one too
        let mut answer = 0usize;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, Some(&mut answer));
        answer == 1
    }
}
