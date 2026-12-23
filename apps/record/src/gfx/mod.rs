//! Direct3D 11 device shared by every window, and one DirectComposition swap chain per window.
//! The swap chains carry premultiplied alpha, so transparent pixels show the desktop or the
//! Windows 11 Mica/Acrylic backdrop behind the window.

pub mod painter;
pub mod surface;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, Result};

#[derive(Clone)]
pub struct Device {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    factory: IDXGIFactory2,
    pub dxgi: IDXGIDevice,
}

impl Device {
    pub fn new() -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut device = None;
            let mut ctx = None;
            let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
            if D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), flags, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).is_err()
            {
                // WARP keeps the bar alive on a broken GPU driver (it only draws a few hundred triangles).
                D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), flags, Some(&levels),
                    D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            }
            let device: ID3D11Device = device.unwrap();
            let dxgi: IDXGIDevice = device.cast()?;
            // One queued frame: lowest latency and least memory for a UI that redraws on events.
            if let Ok(d1) = dxgi.cast::<IDXGIDevice1>() { let _ = d1.SetMaximumFrameLatency(1); }
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            Ok(Device { device, ctx: ctx.unwrap(), factory, dxgi })
        }
    }

    /// The graphics driver restarted or the chip went away: everything made with this is useless.
    pub fn lost(&self) -> bool { unsafe { self.device.GetDeviceRemovedReason() }.is_err() }
}

/// A window's composition swap chain.
pub struct Swap {
    swap: IDXGISwapChain1,
    _dcomp: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    rtv: Option<ID3D11RenderTargetView>,
    pub size: (u32, u32),
}

impl Swap {
    pub fn new(dev: &Device, hwnd: HWND, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let sd = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1),
                Height: h.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = dev.factory.CreateSwapChainForComposition(&dev.device, &sd, None)?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&dev.dxgi)?;
            let target = dc.CreateTargetForHwnd(hwnd, true)?;
            let visual = dc.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dc.Commit()?;
            let mut s = Swap { swap, _dcomp: Some((dc, target, visual)), rtv: None, size: (w.max(1), h.max(1)) };
            s.create_rtv(dev)?;
            Ok(s)
        }
    }

    /// For a big window without see-through parts: Windows can show it without composing it first.
    pub fn opaque(dev: &Device, hwnd: HWND, w: u32, h: u32) -> Result<Self> {
        unsafe {
            let mut sd = DXGI_SWAP_CHAIN_DESC1 {
                Width: w.max(1), Height: h.max(1), Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..Default::default()
            };
            let swap = dev.factory.CreateSwapChainForHwnd(&dev.device, hwnd, &sd, None, None).or_else(|_| {
                // older or simpler graphics layers only take the defaults
                (sd.Scaling, sd.AlphaMode) = (DXGI_SCALING_STRETCH, DXGI_ALPHA_MODE_UNSPECIFIED);
                dev.factory.CreateSwapChainForHwnd(&dev.device, hwnd, &sd, None, None)
            })?;
            let mut s = Swap { swap, _dcomp: None, rtv: None, size: (w.max(1), h.max(1)) };
            s.create_rtv(dev)?;
            Ok(s)
        }
    }

    fn create_rtv(&mut self, dev: &Device) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut rtv = None;
            dev.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.rtv = rtv;
        }
        Ok(())
    }

    pub fn resize(&mut self, dev: &Device, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size { return; }
        self.rtv = None;
        unsafe {
            dev.ctx.OMSetRenderTargets(None, None);
            dev.ctx.Flush();
            if self.swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).is_ok() { self.size = (w, h); }
        }
        let _ = self.create_rtv(dev);
    }

    pub fn rtv(&self) -> Option<&ID3D11RenderTargetView> { self.rtv.as_ref() }

    /// Present with vsync: animation (the selection glow, sheet slide) is paced by the display
    /// instead of a busy loop.
    pub fn present(&self) { unsafe { let _ = self.swap.Present(1, DXGI_PRESENT(0)); } }
}

/// Compile HLSL at runtime with the OS shader compiler (d3dcompiler_47.dll ships with Windows).
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let entry_c = std::ffi::CString::new(entry).unwrap();
        let target_c = std::ffi::CString::new(target).unwrap();
        let r = D3DCompile(src.as_ptr() as _, src.len(), PCSTR(c"record.hlsl".as_ptr() as _), None, None,
            PCSTR(entry_c.as_ptr() as _), PCSTR(target_c.as_ptr() as _), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0,
            &mut code, Some(&mut err));
        if r.is_err() {
            let msg = err.map(|b: ID3DBlob| {
                let s = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
                String::from_utf8_lossy(s).into_owned()
            }).unwrap_or_default();
            return Err(format!("{entry}: {msg}"));
        }
        let b: ID3DBlob = code.unwrap();
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

/// Upload an opaque BGRA image (the frozen screen) as an immutable shader resource.
pub fn texture_from_bgra(dev: &Device, w: u32, h: u32, bgra: &[u8]) -> Option<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: bgra.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
    unsafe {
        let mut tex = None;
        dev.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).ok()?;
        let tex: ID3D11Texture2D = tex?;
        let mut srv = None;
        dev.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
        srv
    }
}
