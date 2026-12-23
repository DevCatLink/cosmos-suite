//! Windows' touch keyboard (TabTip) for typing into the stream with the touchscreen. Toggled through
//! the undocumented-but-stable ITipInvocation COM interface that Windows' own taskbar button uses;
//! keys it types reach the stream through the keyboard hook like real ones.

use std::ffi::c_void;

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{GUID, HRESULT, IUnknown, Interface};

const CLSID_UIHOSTNOLAUNCH: GUID = GUID::from_u128(0x4ce576fa_83dc_4f88_951c_9d0782b4e376);
const IID_ITIPINVOCATION: GUID = GUID::from_u128(0x37c994e7_432b_4834_a2f7_dce1f13b834b);

fn try_toggle() -> bool {
    unsafe {
        let Ok(unk) = CoCreateInstance::<_, IUnknown>(&CLSID_UIHOSTNOLAUNCH, None, CLSCTX_INPROC_SERVER | CLSCTX_LOCAL_SERVER) else { return false };
        let mut p: *mut c_void = std::ptr::null_mut();
        if unk.query(&IID_ITIPINVOCATION, &mut p).is_err() || p.is_null() { return false; }
        // vtable: QueryInterface, AddRef, Release, Toggle(HWND)
        let vtbl = *(p as *const *const usize);
        let toggle: extern "system" fn(*mut c_void, *mut c_void) -> HRESULT = std::mem::transmute(*vtbl.add(3));
        let release: extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
        let ok = toggle(p, GetForegroundWindow().0).is_ok();
        release(p);
        ok
    }
}

pub fn toggle() {
    if try_toggle() { return; }
    // TabTip isn't running yet: start it (it shows the keyboard), the next tap toggles
    crate::sys::shell::open(r"C:\Program Files\Common Files\microsoft shared\ink\TabTip.exe");
}
