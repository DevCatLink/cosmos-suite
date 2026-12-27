//! The few Win32 shell / accessibility / DWM entry points Cosmos Select needs, declared by hand.
//! Enabling their windows-rs modules (UI_Shell alone is 3.7 MB of bindings, plus Accessibility,
//! Controls, Ole, Globalization) more than doubles the memory needed to compile the windows crate,
//! which the shared 2-core build box cannot spare. Layouts follow the Windows SDK headers (64-bit).

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, HINSTANCE};
use windows::Win32::System::Com::IStream;
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR};

// ---- notification area (shellapi.h) ----

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETVERSION: u32 = 4;
pub const NIF_MESSAGE: u32 = 0x1;
pub const NIF_ICON: u32 = 0x2;
pub const NIF_TIP: u32 = 0x4;
pub const NIF_INFO: u32 = 0x10;
pub const NIF_SHOWTIP: u32 = 0x80;
pub const NIIF_USER: u32 = 0x4;
pub const NIIF_LARGE_ICON: u32 = 0x20;
pub const NIIF_RESPECT_QUIET_TIME: u32 = 0x80;
pub const NOTIFYICON_VERSION_4: u32 = 4;
/// Tray callback events (NOTIFYICON_VERSION_4: in LOWORD(lParam)).
pub const NIN_SELECT: u32 = 0x400;
pub const NIN_KEYSELECT: u32 = 0x401;

#[repr(C)]
pub struct NOTIFYICONDATAW {
    pub cbSize: u32,
    pub hWnd: HWND,
    pub uID: u32,
    pub uFlags: u32,
    pub uCallbackMessage: u32,
    pub hIcon: HICON,
    pub szTip: [u16; 128],
    pub dwState: u32,
    pub dwStateMask: u32,
    pub szInfo: [u16; 256],
    /// union { uTimeout; uVersion; }
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: HICON,
}

impl Default for NOTIFYICONDATAW {
    fn default() -> Self { unsafe { std::mem::zeroed() } }
}

// ---- known folders (shlobj.h / knownfolders.h) ----

pub const FOLDERID_PICTURES: GUID = GUID::from_u128(0x33e28130_4e1e_4676_835a_98395c3bc3bb);

// ---- DWM ----

#[repr(C)]
#[derive(Default)]
pub struct MARGINS { pub cxLeftWidth: i32, pub cxRightWidth: i32, pub cyTopHeight: i32, pub cyBottomHeight: i32 }

// ---- touch / pen feedback (winuser.h FEEDBACK_TYPE) ----

/// FEEDBACK_TOUCH_CONTACTVISUALIZATION (1) … FEEDBACK_GESTURE_PRESSANDTAP (11): every visual
/// touch/pen feedback Windows draws on top of a window.
pub const FEEDBACK_ALL: std::ops::RangeInclusive<i32> = 1..=11;

pub type WINEVENTPROC = unsafe extern "system" fn(isize, u32, HWND, i32, i32, u32, u32);
pub const EVENT_SYSTEM_FOREGROUND: u32 = 3;
pub const WINEVENT_OUTOFCONTEXT: u32 = 0;
pub const WINEVENT_SKIPOWNPROCESS: u32 = 2;

/// GetUserPreferredUILanguages: names like "de-DE".
pub const MUI_LANGUAGE_NAME: u32 = 0x8;

// ---- clipboard formats ----
pub const CF_DIB: u32 = 8;
pub const CF_UNICODETEXT: u32 = 13;

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn Shell_NotifyIconW(message: u32, data: *const NOTIFYICONDATAW) -> BOOL;
    pub fn ShellExecuteW(hwnd: HWND, op: PCWSTR, file: PCWSTR, params: PCWSTR, dir: PCWSTR, show: i32) -> HINSTANCE;
    pub fn SHGetKnownFolderPath(id: *const GUID, flags: u32, token: *mut c_void, path: *mut PWSTR) -> HRESULT;
    pub fn SetCurrentProcessExplicitAppUserModelID(id: PCWSTR) -> HRESULT;
}

#[link(name = "shlwapi")]
unsafe extern "system" {
    fn SHCreateMemStream(init: *const u8, size: u32) -> *mut c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn SetWinEventHook(min: u32, max: u32, module: isize, proc_: WINEVENTPROC, pid: u32, tid: u32, flags: u32) -> isize;
    pub fn UnhookWinEvent(hook: isize) -> BOOL;
    pub fn SetWindowFeedbackSetting(hwnd: HWND, feedback: i32, flags: u32, size: u32, config: *const c_void) -> BOOL;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    pub fn DwmExtendFrameIntoClientArea(hwnd: HWND, margins: *const MARGINS) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    /// (The windows-rs binding needs the Security module only for the attributes pointer.)
    pub fn CreateMutexW(attributes: *const c_void, initial_owner: BOOL, name: PCWSTR) -> windows::Win32::Foundation::HANDLE;
    pub fn GetUserPreferredUILanguages(flags: u32, count: *mut u32, buffer: PWSTR, size: *mut u32) -> BOOL;
}

/// An empty in-memory IStream.
pub fn mem_stream() -> Option<IStream> {
    let p = unsafe { SHCreateMemStream(std::ptr::null(), 0) };
    if p.is_null() { None } else { Some(unsafe { IStream::from_raw(p) }) }
}

// ---- IDataTransferManagerInterop (shobjidl_core.h): the Windows share sheet for a desktop window ----

const IID_DATA_TRANSFER_MANAGER_INTEROP: GUID = GUID::from_u128(0x3a3dcd6c_3eab_43dc_bcde_45671ce800c8);

#[repr(C)]
struct InteropVtbl {
    _unknown: [usize; 3],
    get_for_window: unsafe extern "system" fn(*mut c_void, HWND, *const GUID, *mut *mut c_void) -> HRESULT,
    show_share_ui_for_window: unsafe extern "system" fn(*mut c_void, HWND) -> HRESULT,
}

pub struct ShareInterop(IUnknown);

impl ShareInterop {
    pub fn new() -> windows::core::Result<Self> {
        let f: IUnknown = windows::core::factory::<windows::ApplicationModel::DataTransfer::DataTransferManager, IUnknown>()?;
        let mut p = std::ptr::null_mut();
        unsafe { f.query(&IID_DATA_TRANSFER_MANAGER_INTEROP, &mut p).ok()?; }
        Ok(ShareInterop(unsafe { IUnknown::from_raw(p) }))
    }

    fn vtbl(&self) -> &InteropVtbl { unsafe { &**(self.0.as_raw() as *const *const InteropVtbl) } }

    pub fn manager(&self, hwnd: HWND) -> windows::core::Result<windows::ApplicationModel::DataTransfer::DataTransferManager> {
        use windows::ApplicationModel::DataTransfer::DataTransferManager;
        let mut p = std::ptr::null_mut();
        unsafe {
            (self.vtbl().get_for_window)(self.0.as_raw(), hwnd, &DataTransferManager::IID, &mut p).ok()?;
            Ok(DataTransferManager::from_raw(p))
        }
    }

    pub fn show(&self, hwnd: HWND) -> windows::core::Result<()> {
        unsafe { (self.vtbl().show_share_ui_for_window)(self.0.as_raw(), hwnd).ok() }
    }
}

/// Bring one of our windows to the front with the keyboard, also when it was opened by a keyboard
/// hook while another app is in use: Windows then refuses a plain SetForegroundWindow.
pub fn take_front(h: HWND) -> bool {
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY};
    use windows::Win32::UI::WindowsAndMessaging::{BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow, SetForegroundWindow};
    unsafe {
        if SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h { return true; }
        let fg = GetForegroundWindow();
        let (theirs, ours) = (GetWindowThreadProcessId(fg, None), GetCurrentThreadId());
        // (never tied to a frozen program: we would freeze with it)
        if theirs != 0 && theirs != ours && !IsHungAppWindow(fg).as_bool() {
            let _ = AttachThreadInput(theirs, ours, true);
            let _ = SetForegroundWindow(h);
            let _ = BringWindowToTop(h);
            let _ = AttachThreadInput(theirs, ours, false);
        }
        if GetForegroundWindow() == h { return true; }
        // a key that means nothing (0xE8), so that the last input is ours
        let k = |up: bool| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } } };
        SendInput(&[k(false), k(true)], std::mem::size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(h);
        GetForegroundWindow() == h
    }
}
