//! Tells an app that Windows took its graphics device away.

use std::sync::Arc;

use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Device4};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, RegisterWaitForSingleObject, UnregisterWaitEx, WT_EXECUTEONLYONCE};
use windows::core::Interface;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Calls `wake` once, from a thread of Windows, when the device is lost. An app that has nothing to do
/// draws no frames, so without this its window would stay blank until the next mouse move.
pub struct LossWatch {
    device: ID3D11Device4,
    cookie: u32,
    event: HANDLE,
    wait: HANDLE,
    /// (a thin pointer to it is what Windows hands back)
    _wake: Box<Wake>,
}

unsafe extern "system" fn lost(wake: *mut core::ffi::c_void, _: u8) { unsafe { (*(wake as *const Wake))() } }

impl LossWatch {
    /// None on Windows versions that can't tell.
    pub fn new(device: &ID3D11Device, wake: Arc<dyn Fn() + Send + Sync>) -> Option<LossWatch> {
        let device: ID3D11Device4 = device.cast().ok()?;
        let wake: Box<Wake> = Box::new(wake);
        unsafe {
            let event = CreateEventW(None, true, false, None).ok()?;
            let Ok(cookie) = device.RegisterDeviceRemovedEvent(event) else { let _ = CloseHandle(event); return None };
            let mut wait = HANDLE::default();
            if RegisterWaitForSingleObject(&mut wait, event, Some(lost), Some(&*wake as *const Wake as _), INFINITE, WT_EXECUTEONLYONCE).is_err() {
                device.UnregisterDeviceRemoved(cookie);
                let _ = CloseHandle(event);
                return None;
            }
            Some(LossWatch { device, cookie, event, wait, _wake: wake })
        }
    }
}

impl Drop for LossWatch {
    fn drop(&mut self) {
        unsafe {
            self.device.UnregisterDeviceRemoved(self.cookie);
            let _ = UnregisterWaitEx(self.wait, Some(INVALID_HANDLE_VALUE)); // waits for a running call
            let _ = CloseHandle(self.event);
        }
    }
}
