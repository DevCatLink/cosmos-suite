//! The recording's own Direct3D 11 device. Capture frames, the compositor, the NV12 ring and the
//! hardware encoder all live on it, so a frame never leaves video memory. It is separate from the
//! UI device: the immediate context is driven by the record thread only (the encoder reaches it
//! through the DXGI device manager, which locks it; hence multithread protection).

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::Interface;

pub struct RecDevice {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    /// Hands the device to Media Foundation (hardware encoder, camera video processor).
    pub manager: Option<IMFDXGIDeviceManager>,
}

impl RecDevice {
    pub fn new() -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("Direct3D: {} (0x{:08X})", r.message(), r.code().0);
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, Some(&levels), D3D11_SDK_VERSION,
                Some(&mut device), None, Some(&mut ctx)).map_err(e)?;
            let device: ID3D11Device = device.unwrap();
            let ctx: ID3D11DeviceContext = ctx.unwrap();
            if let Ok(mt) = ctx.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); }
            let dxgi: IDXGIDevice = device.cast().map_err(e)?;
            let mut token = 0u32;
            let mut m = None;
            let manager = if MFCreateDXGIDeviceManager(&mut token, &mut m).is_ok() {
                m.filter(|m: &IMFDXGIDeviceManager| m.ResetDevice(&device, token).is_ok())
            } else { None };
            Ok(RecDevice { device, ctx, dxgi, manager })
        }
    }
}
