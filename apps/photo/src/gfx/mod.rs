//! Direct3D 11 device, swap chain and shader helpers.
//! One hardware device is shared by the UI and the photo pipeline.

pub mod painter;
pub mod shader_cache;

use windows::Win32::Foundation::{HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, Result};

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

/// The Direct3D device without a window. Creating it is one of the slow parts of a start, so it
/// happens on a thread of its own while the window opens.
pub struct Device {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
}

impl Device {
    pub fn new() -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut device = None;
            let mut ctx = None;
            let (pref, kind) = preferred_adapter();
            D3D11CreateDevice(pref.as_ref(), kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            Ok(Device { device: device.unwrap(), ctx: ctx.unwrap() })
        }
    }
}

impl Gfx {
    pub fn new(Device { device, ctx }: Device, hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let dxgi_dev: IDXGIDevice = device.cast()?;
            let adapter = dxgi_dev.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&desc.Description[..n]);
            let factory: IDXGIFactory2 = adapter.GetParent()?;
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

    pub fn present(&self) {
        unsafe {
            let _ = self.swap.Present(1, DXGI_PRESENT(0));
        }
    }

    /// The graphics driver was reset, updated or removed: nothing can be drawn with this device.
    pub fn lost(&self) -> bool { unsafe { self.device.GetDeviceRemovedReason() }.is_err() }
}

/// Compile HLSL with the OS shader compiler (d3dcompiler_47.dll ships with Windows), or take the
/// result of an earlier start from the cache.
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    shader_cache::get(src, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, || compile_now(src, entry, target))
}

fn compile_now(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let entry_c = std::ffi::CString::new(entry).unwrap();
        let target_c = std::ffi::CString::new(target).unwrap();
        let r = D3DCompile(src.as_ptr() as _, src.len(), PCSTR(c"galaxyphoto.hlsl".as_ptr().cast()), None, None,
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

/// A 2D texture with the views the pipeline needs. Render targets are recreated only when the
/// size or format changes, so the per-frame cost is zero.
#[derive(Default)]
pub struct Target {
    pub tex: Option<ID3D11Texture2D>,
    pub rtv: Option<ID3D11RenderTargetView>,
    pub srv: Option<ID3D11ShaderResourceView>,
    pub w: u32,
    pub h: u32,
    pub format: DXGI_FORMAT,
    pub mips: u32,
}

impl Target {
    /// Make sure the target exists with this size and format. `mips` > 1 adds a mip chain
    /// (GenerateMips-capable) for the photo source.
    pub fn ensure(&mut self, device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, mips: u32) -> bool {
        let (w, h) = (w.max(1), h.max(1));
        if self.tex.is_some() && self.w == w && self.h == h && self.format == format && self.mips == mips { return true; }
        *self = Target::default();
        let d = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: mips, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            MiscFlags: if mips > 1 { D3D11_RESOURCE_MISC_GENERATE_MIPS.0 as u32 } else { 0 },
            ..Default::default()
        };
        unsafe {
            let mut tex = None;
            if device.CreateTexture2D(&d, None, Some(&mut tex)).is_err() { return false; }
            let tex: ID3D11Texture2D = tex.unwrap();
            let mut rtv = None;
            let mut srv = None;
            // the RTV addresses mip 0; the SRV sees the whole chain
            if device.CreateRenderTargetView(&tex, None, Some(&mut rtv)).is_err() { return false; }
            if device.CreateShaderResourceView(&tex, None, Some(&mut srv)).is_err() { return false; }
            *self = Target { tex: Some(tex), rtv, srv, w, h, format, mips };
        }
        true
    }

    pub fn release(&mut self) { *self = Target::default(); }

    /// Bytes of GPU memory (for the performance read-out).
    pub fn bytes(&self) -> u64 {
        if self.tex.is_none() { return 0; }
        let bpp = match self.format {
            DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
            DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_UNORM => 8,
            DXGI_FORMAT_R16_FLOAT | DXGI_FORMAT_R16_UNORM => 2,
            _ => 4,
        };
        let base = self.w as u64 * self.h as u64 * bpp;
        if self.mips > 1 { base * 4 / 3 } else { base }
    }
}

/// Immutable texture from CPU pixels (raw mosaic, decoded JPEG, placed images, curve LUTs).
pub fn texture(device: &ID3D11Device, w: u32, h: u32, format: DXGI_FORMAT, data: &[u8], pitch: u32)
    -> std::result::Result<(ID3D11Texture2D, ID3D11ShaderResourceView), String>
{
    let d = D3D11_TEXTURE2D_DESC {
        Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 };
    unsafe {
        let mut tex = None;
        device.CreateTexture2D(&d, Some(&init), Some(&mut tex)).map_err(|e| format!("texture {w}x{h}: {e}"))?;
        let tex: ID3D11Texture2D = tex.unwrap();
        let mut srv = None;
        device.CreateShaderResourceView(&tex, None, Some(&mut srv)).map_err(|e| e.to_string())?;
        Ok((tex, srv.unwrap()))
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
