//! Hand-written declarations for the few Win32 calls Cosmos Display needs from the Shell,
//! SetupAPI/newdev and synthetic-pointer APIs. Declaring them here instead of enabling the
//! `windows` crate's Win32_UI_Shell / DeviceAndDriverInstallation / UI_Controls / Ole features
//! removes ~6 MB of bindings from the build: the full crate didn't fit in the build machine's
//! memory. Layouts are the documented 64-bit (ARM64) ones.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

use windows::core::{BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::UI::Input::Pointer::{POINTER_PEN_INFO, POINTER_TOUCH_INFO};
use windows::Win32::UI::WindowsAndMessaging::HICON;

// ------------------------------------------------------------------ shell32: tray icon, elevation, app id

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
    /// union { uTimeout; uVersion }
    pub uVersion: u32,
    pub szInfoTitle: [u16; 64],
    pub dwInfoFlags: u32,
    pub guidItem: GUID,
    pub hBalloonIcon: HICON,
}

impl Default for NOTIFYICONDATAW {
    fn default() -> Self { unsafe { std::mem::zeroed() } }
}

pub const NIM_ADD: u32 = 0;
pub const NIM_MODIFY: u32 = 1;
pub const NIM_DELETE: u32 = 2;
pub const NIM_SETVERSION: u32 = 4;
pub const NIF_MESSAGE: u32 = 1;
pub const NIF_ICON: u32 = 2;
pub const NIF_TIP: u32 = 4;
pub const NIF_SHOWTIP: u32 = 0x80;
pub const NOTIFYICON_VERSION_4: u32 = 4;
pub const NIN_SELECT: u32 = 0x400;
pub const NIN_KEYSELECT: u32 = 0x401;

#[repr(C)]
pub struct SHELLEXECUTEINFOW {
    pub cbSize: u32,
    pub fMask: u32,
    pub hwnd: HWND,
    pub lpVerb: PCWSTR,
    pub lpFile: PCWSTR,
    pub lpParameters: PCWSTR,
    pub lpDirectory: PCWSTR,
    pub nShow: i32,
    pub hInstApp: *mut c_void,
    pub lpIDList: *mut c_void,
    pub lpClass: PCWSTR,
    pub hkeyClass: *mut c_void,
    pub dwHotKey: u32,
    /// union { hIcon; hMonitor }
    pub hIcon: *mut c_void,
    pub hProcess: HANDLE,
}

impl Default for SHELLEXECUTEINFOW {
    fn default() -> Self { unsafe { std::mem::zeroed() } }
}

pub const SEE_MASK_NOCLOSEPROCESS: u32 = 0x40;

windows_link::link!("shell32.dll" "system" fn Shell_NotifyIconW(message: u32, data: *const NOTIFYICONDATAW) -> BOOL);
windows_link::link!("shell32.dll" "system" fn ShellExecuteExW(info: *mut SHELLEXECUTEINFOW) -> BOOL);
windows_link::link!("shell32.dll" "system" fn SetCurrentProcessExplicitAppUserModelID(id: PCWSTR) -> HRESULT);

// ------------------------------------------------------------------ setupapi + newdev: the driver device

pub type HDEVINFO = isize;
pub const INVALID_HDEVINFO: HDEVINFO = -1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SP_DEVINFO_DATA {
    pub cbSize: u32,
    pub ClassGuid: GUID,
    pub DevInst: u32,
    pub Reserved: usize,
}

impl SP_DEVINFO_DATA {
    pub fn new() -> Self { SP_DEVINFO_DATA { cbSize: std::mem::size_of::<Self>() as u32, ClassGuid: GUID::zeroed(), DevInst: 0, Reserved: 0 } }
}

pub const GUID_DEVCLASS_DISPLAY: GUID = GUID::from_u128(0x4d36e968_e325_11ce_bfc1_08002be10318);
pub const DIGCF_PRESENT: u32 = 2;
pub const DIGCF_ALLCLASSES: u32 = 4;
pub const SPDRP_HARDWAREID: u32 = 1;
pub const SPDRP_SERVICE: u32 = 4;
pub const DICD_GENERATE_ID: u32 = 1;
pub const DIF_REGISTERDEVICE: u32 = 0x19;
pub const INSTALLFLAG_FORCE: u32 = 1;

windows_link::link!("setupapi.dll" "system" fn SetupDiGetClassDevsW(class: *const GUID, enumerator: PCWSTR, parent: HWND, flags: u32) -> HDEVINFO);
windows_link::link!("setupapi.dll" "system" fn SetupDiEnumDeviceInfo(set: HDEVINFO, index: u32, data: *mut SP_DEVINFO_DATA) -> BOOL);
windows_link::link!("setupapi.dll" "system" fn SetupDiGetDeviceRegistryPropertyW(set: HDEVINFO, data: *const SP_DEVINFO_DATA, property: u32, regtype: *mut u32, buf: *mut u8, size: u32, required: *mut u32) -> BOOL);
windows_link::link!("setupapi.dll" "system" fn SetupDiDestroyDeviceInfoList(set: HDEVINFO) -> BOOL);
windows_link::link!("setupapi.dll" "system" fn SetupDiCreateDeviceInfoList(class: *const GUID, parent: HWND) -> HDEVINFO);
windows_link::link!("setupapi.dll" "system" fn SetupDiCreateDeviceInfoW(set: HDEVINFO, name: PCWSTR, class: *const GUID, description: PCWSTR, parent: HWND, flags: u32, data: *mut SP_DEVINFO_DATA) -> BOOL);
windows_link::link!("setupapi.dll" "system" fn SetupDiSetDeviceRegistryPropertyW(set: HDEVINFO, data: *mut SP_DEVINFO_DATA, property: u32, buf: *const u8, size: u32) -> BOOL);
windows_link::link!("setupapi.dll" "system" fn SetupDiCallClassInstaller(function: u32, set: HDEVINFO, data: *const SP_DEVINFO_DATA) -> BOOL);
windows_link::link!("newdev.dll" "system" fn UpdateDriverForPlugAndPlayDevicesW(parent: HWND, hwid: PCWSTR, inf: PCWSTR, flags: u32, reboot: *mut BOOL) -> BOOL);
windows_link::link!("newdev.dll" "system" fn DiUninstallDevice(parent: HWND, set: HDEVINFO, data: *const SP_DEVINFO_DATA, flags: u32, reboot: *mut BOOL) -> BOOL);
windows_link::link!("newdev.dll" "system" fn DiUninstallDriverW(parent: HWND, inf: PCWSTR, flags: u32, reboot: *mut BOOL) -> BOOL);

// ------------------------------------------------------------------ user32: synthetic pen / touch

pub type HSYNTHETICPOINTERDEVICE = *mut c_void;
pub const PT_TOUCH: u32 = 2;
pub const PT_PEN: u32 = 3;
pub const POINTER_FEEDBACK_DEFAULT: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub union POINTER_TYPE_INFO_0 {
    pub touchInfo: POINTER_TOUCH_INFO,
    pub penInfo: POINTER_PEN_INFO,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct POINTER_TYPE_INFO {
    pub r#type: u32,
    pub Anonymous: POINTER_TYPE_INFO_0,
}

windows_link::link!("user32.dll" "system" fn CreateSyntheticPointerDevice(kind: u32, max: u32, mode: u32) -> HSYNTHETICPOINTERDEVICE);
windows_link::link!("user32.dll" "system" fn DestroySyntheticPointerDevice(device: HSYNTHETICPOINTERDEVICE));
windows_link::link!("user32.dll" "system" fn InjectSyntheticPointerInput(device: HSYNTHETICPOINTERDEVICE, info: *const POINTER_TYPE_INFO, count: u32) -> BOOL);

// ------------------------------------------------------------------ ICodecAPI::SetValue without the Ole/Variant bindings

/// VARIANT (24 bytes on 64-bit) holding a VT_UI4 or VT_BOOL.
#[repr(C)]
pub struct Variant { vt: u16, r1: u16, r2: u16, r3: u16, val: u64, pad: u64 }

impl Variant {
    pub fn u32(v: u32) -> Self { Variant { vt: 19, r1: 0, r2: 0, r3: 0, val: v as u64, pad: 0 } } // VT_UI4
    pub fn bool(v: bool) -> Self { Variant { vt: 11, r1: 0, r2: 0, r3: 0, val: if v { 0xFFFF } else { 0 }, pad: 0 } } // VT_BOOL, VARIANT_TRUE = -1 (16-bit)
}

/// `ICodecAPI::SetValue` (vtable slot 9: IUnknown x3, IsSupported, IsModifiable, GetParameterRange,
/// GetParameterValues, GetDefaultValue, GetValue, SetValue).
pub unsafe fn codec_set(codec: &windows::Win32::Media::MediaFoundation::ICodecAPI, key: &GUID, v: &Variant) -> HRESULT {
    use windows::core::Interface;
    type SetValue = unsafe extern "system" fn(*mut c_void, *const GUID, *const Variant) -> HRESULT;
    unsafe {
        let this = codec.as_raw();
        let vtbl = *(this as *const *const usize);
        let f: SetValue = std::mem::transmute(*vtbl.add(9));
        f(this, key, v)
    }
}

// ------------------------------------------------------------------ kernel32 / user32 odds and ends

windows_link::link!("kernel32.dll" "system" fn ReadFile(file: HANDLE, buf: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> BOOL);
windows_link::link!("kernel32.dll" "system" fn WriteFile(file: HANDLE, buf: *const u8, len: u32, written: *mut u32, overlapped: *mut c_void) -> BOOL);
windows_link::link!("kernel32.dll" "system" fn ConnectNamedPipe(pipe: HANDLE, overlapped: *mut c_void) -> BOOL);
windows_link::link!("user32.dll" "system" fn AllowSetForegroundWindow(pid: u32) -> BOOL);
