//! A few Win32 functions declared by hand instead of enabling large `windows` crate features
//! (Accessibility, Globalization, WinSock, WLAN, …): the bindings crate then compiles in a
//! fraction of the memory on the shared build machine. Signatures follow the Windows SDK.

#![allow(non_snake_case, clippy::upper_case_acronyms)]

use std::ffi::c_void;

use windows::Win32::Foundation::{HANDLE, HWND};
use windows::core::{BOOL, GUID, PCWSTR, PWSTR};

pub type HWINEVENTHOOK = isize;
pub type WinEventProc = unsafe extern "system" fn(HWINEVENTHOOK, u32, HWND, i32, i32, u32, u32);

pub const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
pub const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
pub const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
pub const EVENT_OBJECT_DESTROY: u32 = 0x8001;
pub const EVENT_OBJECT_SHOW: u32 = 0x8002;
pub const EVENT_OBJECT_HIDE: u32 = 0x8003;
pub const EVENT_OBJECT_NAMECHANGE: u32 = 0x800C;
pub const EVENT_OBJECT_CLOAKED: u32 = 0x8017;
pub const EVENT_OBJECT_UNCLOAKED: u32 = 0x8018;
pub const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
pub const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
pub const WINEVENT_OUTOFCONTEXT: u32 = 0;
pub const WINEVENT_SKIPOWNPROCESS: u32 = 2;
pub const OBJID_WINDOW: i32 = 0;
pub const WM_MOUSELEAVE: u32 = 0x02A3;

#[repr(C)]
pub struct MARGINS { pub left: i32, pub right: i32, pub top: i32, pub bottom: i32 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ConnectivityHint { pub level: i32, pub cost: i32, pub approaching_limit: u8, pub over_limit: u8, pub roaming: u8 }
pub const HINT_INTERNET: i32 = 3;
pub const HINT_CONSTRAINED_INTERNET: i32 = 4;
pub const HINT_LOCAL: i32 = 2;

#[repr(C)]
pub struct WlanInterfaceInfo { pub guid: GUID, pub description: [u16; 256], pub state: i32 }
#[repr(C)]
pub struct WlanInterfaceList { pub count: u32, pub index: u32, pub items: [WlanInterfaceInfo; 1] }
/// WLAN_CONNECTION_ATTRIBUTES (only the fields we read are named).
#[repr(C)]
pub struct WlanConnection {
    pub state: i32,
    pub mode: i32,
    pub profile: [u16; 256],
    pub ssid_len: u32,
    pub ssid: [u8; 32],
    pub bss_type: i32,
    pub bssid: [u8; 6],
    pub phy_type: i32,
    pub phy_index: u32,
    pub signal_quality: u32,
    pub rx_rate: u32,
    pub tx_rate: u32,
    // security attributes follow; not read
}
pub const WLAN_CONNECTED: i32 = 1;
pub const WLAN_OPCODE_CURRENT_CONNECTION: i32 = 7;
pub const WLAN_OPCODE_CHANNEL_NUMBER: i32 = 8;
pub const WLAN_SOURCE_ACM: u32 = 0x8;
pub const WLAN_SOURCE_MSM: u32 = 0x10;
pub type WlanCallback = unsafe extern "system" fn(*mut c_void, *mut c_void);

#[link(name = "user32")]
unsafe extern "system" {
    pub fn SetWinEventHook(min: u32, max: u32, module: isize, proc_: WinEventProc, pid: u32, tid: u32, flags: u32) -> HWINEVENTHOOK;
    pub fn UnhookWinEvent(h: HWINEVENTHOOK) -> BOOL;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    pub fn DwmExtendFrameIntoClientArea(hwnd: HWND, m: *const MARGINS) -> i32;
}

/// ARM64 thread context (winnt.h ARM64_NT_CONTEXT, 0x390 bytes): only the fields the hang
/// sampler reads are named.
#[cfg(target_arch = "aarch64")]
#[repr(C, align(16))]
pub struct ThreadContext { pub flags: u32, pub cpsr: u32, pub x: [u64; 31], pub sp: u64, pub pc: u64, pub rest: [u8; 0x390 - 0x110] }
#[cfg(target_arch = "aarch64")]
pub const CONTEXT_FULL: u32 = 0x0040_0007;
/// The same for x64 (winnt.h CONTEXT, 0x4D0 bytes).
#[cfg(target_arch = "x86_64")]
#[repr(C, align(16))]
pub struct ThreadContext { pub home: [u64; 6], pub flags: u32, pub mxcsr: u32, pub to_rsp: [u8; 0x98 - 0x38], pub sp: u64, pub to_rip: [u8; 0xF8 - 0xA0], pub pc: u64, pub rest: [u8; 0x4D0 - 0x100] }
/// Control and integer registers.
#[cfg(target_arch = "x86_64")]
pub const CONTEXT_FULL: u32 = 0x0010_0003;

#[link(name = "kernel32")]
unsafe extern "system" {
    pub fn GetThreadContext(thread: HANDLE, ctx: *mut ThreadContext) -> BOOL;
    pub fn GetCurrentThreadStackLimits(low: *mut usize, high: *mut usize);
    pub fn GetTimeFormatEx(locale: PCWSTR, flags: u32, time: *const c_void, format: PCWSTR, out: PWSTR, n: i32) -> i32;
    pub fn GetDateFormatEx(locale: PCWSTR, flags: u32, date: *const c_void, format: PCWSTR, out: PWSTR, n: i32, cal: PCWSTR) -> i32;
    pub fn GetApplicationUserModelId(process: HANDLE, len: *mut u32, out: PWSTR) -> i32;
    pub fn SetUnhandledExceptionFilter(f: Option<unsafe extern "system" fn(*const c_void) -> i32>) -> *const c_void;
    pub fn FindFirstChangeNotificationW(path: PCWSTR, subtree: BOOL, filter: u32) -> HANDLE;
    pub fn FindNextChangeNotification(h: HANDLE) -> BOOL;
}
pub const TIME_NOSECONDS: u32 = 2;
pub const DATE_SHORTDATE: u32 = 1;
pub const DATE_LONGDATE: u32 = 2;
pub const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 1;
pub const FILE_NOTIFY_CHANGE_DIR_NAME: u32 = 2;
pub const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x10;

#[link(name = "advapi32")]
unsafe extern "system" {
    pub fn ConvertSidToStringSidW(sid: *const c_void, out: *mut PWSTR) -> BOOL;
}

#[link(name = "version")]
unsafe extern "system" {
    pub fn GetFileVersionInfoSizeW(file: PCWSTR, handle: *mut u32) -> u32;
    pub fn GetFileVersionInfoW(file: PCWSTR, handle: u32, len: u32, data: *mut c_void) -> BOOL;
    pub fn VerQueryValueW(block: *const c_void, sub: PCWSTR, out: *mut *mut c_void, len: *mut u32) -> BOOL;
}

#[link(name = "iphlpapi")]
unsafe extern "system" {
    pub fn NotifyNetworkConnectivityHintChange(cb: unsafe extern "system" fn(*const c_void, ConnectivityHint), ctx: *const c_void, initial: u8, handle: *mut HANDLE) -> u32;
    pub fn GetNetworkConnectivityHint(hint: *mut ConnectivityHint) -> u32;
    pub fn CancelMibChangeNotify2(handle: HANDLE) -> u32;
}

#[link(name = "wlanapi")]
unsafe extern "system" {
    pub fn WlanOpenHandle(version: u32, reserved: *const c_void, negotiated: *mut u32, handle: *mut HANDLE) -> u32;
    pub fn WlanCloseHandle(handle: HANDLE, reserved: *const c_void) -> u32;
    pub fn WlanEnumInterfaces(handle: HANDLE, reserved: *const c_void, list: *mut *mut WlanInterfaceList) -> u32;
    pub fn WlanQueryInterface(handle: HANDLE, guid: *const GUID, opcode: i32, reserved: *const c_void, size: *mut u32, data: *mut *mut c_void, kind: *mut i32) -> u32;
    pub fn WlanRegisterNotification(handle: HANDLE, source: u32, ignore_dup: BOOL, cb: WlanCallback, ctx: *const c_void, reserved: *const c_void, prev: *mut u32) -> u32;
    pub fn WlanFreeMemory(p: *const c_void);
}

#[repr(C)]
#[derive(Default)]
pub struct SystemBatteryState {
    pub ac_online: u8, pub present: u8, pub charging: u8, pub discharging: u8, pub spare: [u8; 3], pub tag: u8,
    pub max_capacity: u32, pub remaining: u32, pub rate: i32, pub estimated_time: u32, pub alert1: u32, pub alert2: u32,
}

#[link(name = "powrprof")]
unsafe extern "system" {
    pub fn CallNtPowerInformation(level: i32, input: *const c_void, in_len: u32, output: *mut c_void, out_len: u32) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    pub fn ExitWindowsEx(flags: u32, reason: u32) -> BOOL;
    pub fn LockWorkStation() -> BOOL;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    /// ATTACH_PARENT_PROCESS = u32::MAX
    pub fn AttachConsole(pid: u32) -> BOOL;
}

/// WLAN_AVAILABLE_NETWORK
#[repr(C)]
pub struct WlanAvailable {
    pub profile: [u16; 256],
    pub ssid_len: u32,
    pub ssid: [u8; 32],
    pub bss_type: i32,
    pub bssids: u32,
    pub connectable: BOOL,
    pub not_connectable_reason: u32,
    pub phy_count: u32,
    pub phy_types: [i32; 8],
    pub more_phy: BOOL,
    pub signal: u32,
    pub secure: BOOL,
    pub auth: i32,
    pub cipher: i32,
    pub flags: u32,
    pub reserved: u32,
}
#[repr(C)]
pub struct WlanAvailableList { pub count: u32, pub index: u32, pub items: [WlanAvailable; 1] }
pub const WLAN_NET_CONNECTED: u32 = 1;

#[repr(C)]
pub struct WlanConnectionParameters {
    pub mode: i32,
    pub profile: PCWSTR,
    pub ssid: *const c_void,
    pub bssid_list: *const c_void,
    pub bss_type: i32,
    pub flags: u32,
}

#[link(name = "wlanapi")]
unsafe extern "system" {
    pub fn WlanScan(handle: HANDLE, guid: *const GUID, ssid: *const c_void, ie: *const c_void, reserved: *const c_void) -> u32;
    pub fn WlanGetAvailableNetworkList(handle: HANDLE, guid: *const GUID, flags: u32, reserved: *const c_void, list: *mut *mut WlanAvailableList) -> u32;
    pub fn WlanConnect(handle: HANDLE, guid: *const GUID, params: *const WlanConnectionParameters, reserved: *const c_void) -> u32;
}
