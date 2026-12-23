//! Direct3D 11 device, swap chain and shader helpers.
//! One hardware device is shared by the UI, the compositor and Media Foundation (zero-copy decode).

pub mod painter;
pub mod shader_cache;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, Result};

/// The graphics device by itself: it can be made before there is a window.
pub struct Device { pub device: ID3D11Device, pub ctx: ID3D11DeviceContext, pub adapter_name: String }

pub struct Gfx {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    /// DirectComposition tree that shows the swap chain with per-pixel alpha (for Mica/Acrylic).
    _dcomp: Option<(windows::Win32::Graphics::DirectComposition::IDCompositionDevice,
        windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
        windows::Win32::Graphics::DirectComposition::IDCompositionVisual)>,
    /// True when the window can show through (premultiplied-alpha composition swap chain).
    pub translucent_ok: bool,
    rtv: Option<ID3D11RenderTargetView>,
    pub size: (u32, u32),
    pub adapter_name: String,
}

impl Device {
    pub fn new() -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut device = None;
            let mut ctx = None;
            let (pref, kind) = preferred_adapter();
            // VIDEO_SUPPORT lets Media Foundation decode straight into textures on this device.
            let mut flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
            if D3D11CreateDevice(pref.as_ref(), kind, HMODULE::default(), flags, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)).is_err()
            {
                flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
                D3D11CreateDevice(pref.as_ref(), kind, HMODULE::default(), flags, Some(&levels),
                    D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            }
            let device: ID3D11Device = device.unwrap();
            let ctx: ID3D11DeviceContext = ctx.unwrap();
            // Media Foundation uses the device from its own threads.
            if let Ok(mt) = device.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let dxgi_dev: IDXGIDevice = device.cast()?;
            let adapter = dxgi_dev.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&desc.Description[..n]);
            Ok(Device { device, ctx, adapter_name })
        }
    }
}

impl Gfx {
    /// The picture of window `hwnd`, drawn with `d`.
    pub fn new(d: Device, hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        let Device { device, ctx, adapter_name } = d;
        unsafe {
            let dxgi_dev: IDXGIDevice = device.cast()?;
            let factory: IDXGIFactory2 = dxgi_dev.GetAdapter()?.GetParent()?;
            let sd = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            // Preferred: a composition swap chain with premultiplied alpha, so transparent pixels
            // show the Windows 11 Mica/Acrylic backdrop. Fallback: a plain HWND swap chain.
            let (swap, dcomp) = match Self::composition_swap(&factory, &device, &dxgi_dev, hwnd, &sd) {
                Ok((s, d)) => (s, Some(d)),
                Err(_) => (factory.CreateSwapChainForHwnd(&device, hwnd, &sd, None, None)?, None),
            };
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let translucent_ok = dcomp.is_some();
            let mut g = Gfx { device, ctx, swap, _dcomp: dcomp, translucent_ok, rtv: None, size: (width.max(1), height.max(1)), adapter_name };
            g.create_rtv()?;
            Ok(g)
        }
    }

    fn composition_swap(factory: &IDXGIFactory2, device: &ID3D11Device, dxgi_dev: &IDXGIDevice, hwnd: HWND, sd: &DXGI_SWAP_CHAIN_DESC1)
        -> Result<(IDXGISwapChain1, (windows::Win32::Graphics::DirectComposition::IDCompositionDevice,
            windows::Win32::Graphics::DirectComposition::IDCompositionTarget,
            windows::Win32::Graphics::DirectComposition::IDCompositionVisual))>
    {
        use windows::Win32::Graphics::DirectComposition::*;
        unsafe {
            let mut d = *sd;
            d.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
            d.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
            let swap = factory.CreateSwapChainForComposition(device, &d, None)?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(dxgi_dev)?;
            let target = dc.CreateTargetForHwnd(hwnd, true)?;
            let visual = dc.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dc.Commit()?;
            Ok((swap, (dc, target, visual)))
        }
    }

    fn create_rtv(&mut self) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            let mut rtv = None;
            self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.rtv = rtv;
        }
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size {
            return;
        }
        self.rtv = None;
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.Flush();
            if self.swap.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0)).is_ok() {
                self.size = (w, h);
            }
        }
        let _ = self.create_rtv();
    }

    pub fn backbuffer(&self) -> Option<&ID3D11RenderTargetView> { self.rtv.as_ref() }

    /// Show the frame. False when the graphics device is gone (driver updated, restarted or crashed):
    /// everything made with it has to be made again.
    pub fn present(&self) -> bool {
        unsafe { self.swap.Present(1, DXGI_PRESENT(0)).is_ok() || self.device.GetDeviceRemovedReason().is_ok() }
    }

    /// Let go of the window, so a new `Gfx` can take it over.
    pub fn release_window(&mut self) {
        self.rtv = None;
        self._dcomp = None;
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
        }
    }
}

/// Shader bytecode, kept on disk between starts (one file per entry point and target, so two
/// shaders must not share both).
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    shader_cache::get(src, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, || compile_now(src, entry, target))
}

/// Compile HLSL at runtime with the OS shader compiler (d3dcompiler_47.dll ships with Windows).
pub fn compile_now(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let entry_c = std::ffi::CString::new(entry).unwrap();
        let target_c = std::ffi::CString::new(target).unwrap();
        let r = D3DCompile(src.as_ptr() as _, src.len(), windows::core::s!("galaxy.hlsl"), None, None,
            PCSTR(entry_c.as_ptr() as _), PCSTR(target_c.as_ptr() as _), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0,
            &mut code, Some(&mut err));
        if r.is_err() {
            let msg = err.map(|b: windows::Win32::Graphics::Direct3D::ID3DBlob| {
                let s = std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize());
                String::from_utf8_lossy(s).into_owned()
            }).unwrap_or_default();
            return Err(format!("{entry}: {msg}"));
        }
        let b: windows::Win32::Graphics::Direct3D::ID3DBlob = code.unwrap();
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

/// A texture that can be rendered to and sampled from.
#[derive(Default)]
pub struct RenderTarget {
    pub tex: Option<ID3D11Texture2D>,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub w: u32,
    pub h: u32,
}

impl RenderTarget {
    pub fn ensure(&mut self, device: &ID3D11Device, w: u32, h: u32) { self.ensure_as(device, w, h, DXGI_FORMAT_B8G8R8A8_UNORM); }

    /// The same with another pixel format (a target keeps the one it was made with).
    pub fn ensure_as(&mut self, device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT) {
        if self.tex.is_some() && self.w == w && self.h == h {
            return;
        }
        *self = RenderTarget::default();
        let d = D3D11_TEXTURE2D_DESC {
            Width: w.max(1),
            Height: h.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        unsafe {
            let mut tex = None;
            if device.CreateTexture2D(&d, None, Some(&mut tex)).is_err() {
                return;
            }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut rtv = None;
            let mut srv = None;
            let _ = device.CreateRenderTargetView(&tex, None, Some(&mut rtv));
            let _ = device.CreateShaderResourceView(&tex, None, Some(&mut srv));
            self.tex = Some(tex);
            self.rtv = rtv;
            self.srv = srv;
            self.w = w;
            self.h = h;
        }
    }
}

/// Which GPU to create the device on. x64 builds on AC power ask DXGI for the high-performance
/// GPU (the discrete card on a PC that also has an iGPU), so rendering and the video engine run
/// on the fast one; on the desktop's Ryzen 7 5700X3D (no iGPU) that is the RX 7900 GRE either way.
/// The ARM64 laptop has one GPU and keeps Windows' default, exactly as before.
#[cfg(target_arch = "x86_64")]
fn preferred_adapter() -> (Option<IDXGIAdapter>, D3D_DRIVER_TYPE) {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut ps = SYSTEM_POWER_STATUS::default();
    // ACLineStatus 0 = on battery: let Windows pick (usually the power-saving iGPU)
    if unsafe { GetSystemPowerStatus(&mut ps) }.is_err() || ps.ACLineStatus == 0 { return (None, D3D_DRIVER_TYPE_HARDWARE); }
    let a = unsafe { CreateDXGIFactory1::<IDXGIFactory6>().and_then(|f| f.EnumAdapterByGpuPreference::<IDXGIAdapter>(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)) }.ok();
    // an explicit adapter needs D3D_DRIVER_TYPE_UNKNOWN
    match a { Some(a) => (Some(a), D3D_DRIVER_TYPE_UNKNOWN), None => (None, D3D_DRIVER_TYPE_HARDWARE) }
}
#[cfg(not(target_arch = "x86_64"))]
fn preferred_adapter() -> (Option<IDXGIAdapter>, D3D_DRIVER_TYPE) { (None, D3D_DRIVER_TYPE_HARDWARE) }
