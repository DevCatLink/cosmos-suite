//! AI chips (NPUs). Windows counts their work in the same "GPU Engine" counters as the graphics
//! chip's, told apart only by the adapter's id; DXCore says which adapters are NPUs.

use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::DXCore::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{GUID, HRESULT, Interface, s, w};

/// DXCORE_HARDWARE_TYPE_ATTRIBUTE_NPU (Windows 11 24H2; older versions just list nothing).
const NPU: GUID = GUID::from_u128(0xd46140c4_add7_451b_9e56_06fe8c3b58ed);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chip {
    /// As the counters write it, in lower case: "0x00000000_0x0000d1b1".
    pub luid: String,
    pub name: String,
}

/// The PC's AI chips. The ids change when the driver is restarted, so ask again now and then.
pub fn chips() -> Vec<Chip> { unsafe { read() }.unwrap_or_default() }

/// Loaded by hand: without dxcore.dll (Windows before 2004) the app must start all the same.
unsafe fn factory() -> Option<IDXCoreAdapterFactory> {
    unsafe {
        let dll = LoadLibraryExW(w!("dxcore.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let f = GetProcAddress(dll, s!("DXCoreCreateAdapterFactory"))?;
        let f: unsafe extern "system" fn(*const GUID, *mut *mut core::ffi::c_void) -> HRESULT = std::mem::transmute(f);
        let mut p = std::ptr::null_mut();
        f(&IDXCoreAdapterFactory::IID, &mut p).ok().ok()?;
        (!p.is_null()).then(|| IDXCoreAdapterFactory::from_raw(p))
    }
}

unsafe fn read() -> Option<Vec<Chip>> {
    unsafe {
        let list: IDXCoreAdapterList = factory()?.CreateAdapterList(&[NPU]).ok()?;
        let mut out = vec![];
        for i in 0..list.GetAdapterCount() {
            let Ok(a) = list.GetAdapter::<IDXCoreAdapter>(i) else { continue };
            let mut id = LUID::default();
            if a.GetProperty(InstanceLuid, std::mem::size_of_val(&id), &mut id as *mut _ as _).is_err() { continue; }
            let mut name = vec![0u8; a.GetPropertySize(DriverDescription).unwrap_or(0)];
            if a.GetProperty(DriverDescription, name.len(), name.as_mut_ptr() as _).is_err() { name.clear(); }
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            out.push(Chip { luid: luid(&id), name: String::from_utf8_lossy(&name[..end]).trim().to_string() });
        }
        Some(out)
    }
}

fn luid(l: &LUID) -> String { format!("0x{:08x}_0x{:08x}", l.HighPart, l.LowPart) }

#[cfg(test)]
mod tests {
    #[test]
    fn asking_is_safe() {
        // a PC without one gives an empty list, not an error
        for c in super::chips() { assert_eq!(c.luid.len(), 21); }
        assert_eq!(super::luid(&windows::Win32::Foundation::LUID { HighPart: 0, LowPart: 0xD1B1 }), "0x00000000_0x0000d1b1");
    }
}
