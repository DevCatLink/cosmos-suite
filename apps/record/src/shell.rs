//! The handful of shell32/kernel32 items Cosmos Record needs, declared here instead of enabling
//! the windows crate's `Win32_UI_Shell` module (3.7 MB of bindings: compiling it needs more memory
//! than the shared build machine allows next to the other suite builds). Layouts follow the
//! Windows SDK headers (shellapi.h, shlobj_core.h, knownfolders.h).

#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::UI::WindowsAndMessaging::HICON;
use windows::core::{BOOL, GUID, HRESULT, PCWSTR, PWSTR};

pub const FOLDERID_VIDEOS: GUID = GUID::from_u128(0x18989b1d_99b5_455b_841c_ab7c74e4ddfc);
pub const FOLDERID_SCREENSHOTS: GUID = GUID::from_u128(0xb7bede81_df94_4682_a7d8_57a52620b86f);

pub const FO_DELETE: u32 = 3;
pub const FOF_SILENT: u16 = 0x4;
pub const FOF_NOCONFIRMATION: u16 = 0x10;
pub const FOF_ALLOWUNDO: u16 = 0x40;
pub const FOF_NOERRORUI: u16 = 0x400;
/// Ask before something is deleted for good because it doesn't fit into the recycle bin.
pub const FOF_WANTNUKEWARNING: u16 = 0x4000;

#[repr(C)]
pub struct SHFILEOPSTRUCTW {
    pub hwnd: HWND,
    pub wFunc: u32,
    pub pFrom: PCWSTR,
    pub pTo: PCWSTR,
    pub fFlags: u16,
    pub fAnyOperationsAborted: BOOL,
    pub hNameMappings: *mut core::ffi::c_void,
    pub lpszProgressTitle: PCWSTR,
}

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
/// Tray callback events (WM_USER + 0 / + 1).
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
    /// uTimeout / uVersion (a union of two u32).
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: HICON,
}

impl Default for NOTIFYICONDATAW {
    fn default() -> Self { unsafe { std::mem::zeroed() } }
}

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn SHGetKnownFolderPath(rfid: *const GUID, flags: u32, token: HANDLE, path: *mut PWSTR) -> HRESULT;
    pub fn ShellExecuteW(hwnd: HWND, op: PCWSTR, file: PCWSTR, params: PCWSTR, dir: PCWSTR, show: i32) -> isize;
    pub fn SHFileOperationW(op: *mut SHFILEOPSTRUCTW) -> i32;
    pub fn Shell_NotifyIconW(msg: u32, data: *const NOTIFYICONDATAW) -> BOOL;
    pub fn SetCurrentProcessExplicitAppUserModelID(id: PCWSTR) -> HRESULT;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetDiskFreeSpaceExW(dir: PCWSTR, free_to_caller: *mut u64, total: *mut u64, total_free: *mut u64) -> BOOL;
}

// ---------- crypt32: secrets encrypted for this Windows account (dpapi.h) ----------

pub const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;

#[repr(C)]
pub struct DATA_BLOB { pub cbData: u32, pub pbData: *mut u8 }

#[link(name = "crypt32")]
unsafe extern "system" {
    pub fn CryptProtectData(data: *const DATA_BLOB, descr: *const u16, entropy: *const DATA_BLOB, reserved: *const core::ffi::c_void, prompt: *const core::ffi::c_void, flags: u32, out: *mut DATA_BLOB) -> BOOL;
    pub fn CryptUnprotectData(data: *const DATA_BLOB, descr: *mut PWSTR, entropy: *const DATA_BLOB, reserved: *const core::ffi::c_void, prompt: *const core::ffi::c_void, flags: u32, out: *mut DATA_BLOB) -> BOOL;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

// ---------- files dropped on a window (shellapi.h) ----------

#[link(name = "shell32")]
unsafe extern "system" {
    pub fn DragAcceptFiles(hwnd: HWND, accept: BOOL);
    pub fn DragQueryFileW(drop: isize, file: u32, out: *mut u16, size: u32) -> u32;
    pub fn DragFinish(drop: isize);
}

// ---------- comdlg32: the "open a picture" window (commdlg.h) ----------

pub const OFN_FILEMUSTEXIST: u32 = 0x1000;
pub const OFN_NOCHANGEDIR: u32 = 0x8;
pub const OFN_HIDEREADONLY: u32 = 0x4;

#[repr(C)]
pub struct OPENFILENAMEW {
    pub lStructSize: u32,
    pub hwndOwner: HWND,
    pub hInstance: isize,
    pub lpstrFilter: PCWSTR,
    pub lpstrCustomFilter: PWSTR,
    pub nMaxCustFilter: u32,
    pub nFilterIndex: u32,
    pub lpstrFile: PWSTR,
    pub nMaxFile: u32,
    pub lpstrFileTitle: PWSTR,
    pub nMaxFileTitle: u32,
    pub lpstrInitialDir: PCWSTR,
    pub lpstrTitle: PCWSTR,
    pub Flags: u32,
    pub nFileOffset: u16,
    pub nFileExtension: u16,
    pub lpstrDefExt: PCWSTR,
    pub lCustData: isize,
    pub lpfnHook: isize,
    pub lpTemplateName: PCWSTR,
    pub pvReserved: *mut core::ffi::c_void,
    pub dwReserved: u32,
    pub FlagsEx: u32,
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    pub fn GetOpenFileNameW(p: *mut OPENFILENAMEW) -> BOOL;
}
