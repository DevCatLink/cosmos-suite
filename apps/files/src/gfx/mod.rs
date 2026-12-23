//! Direct3D 11 device, swap chain and shader helpers.
//! Cosmos Files only draws its UI with it (no video), so the device is created without VIDEO_SUPPORT.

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
    /// The device doesn't work any more: `renew` it.
    pub lost: bool,
    pub adapter_name: String,
}

impl Gfx {
    pub fn new(hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
            let mut device = None;
            let mut ctx = None;
            // without a working graphics driver Windows draws in software (WARP): slow, but it starts
            let mut create = |kind| D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx));
            create(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(D3D_DRIVER_TYPE_WARP))?;
            let (Some(device), Some(ctx)) = (device, ctx) else { return Err(windows::Win32::Foundation::E_FAIL.into()) };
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
            let mut g = Gfx { device, ctx, swap, _dcomp: dcomp, translucent_ok, rtv: None, size: (width.max(1), height.max(1)), lost: false, adapter_name };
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
        // (a lost device can't make one: say so, or nothing would be drawn ever again)
        if self.create_rtv().is_err() { self.lost = true; }
    }

    pub fn backbuffer(&self) -> Option<&ID3D11RenderTargetView> { self.rtv.as_ref() }

    pub fn present(&mut self) {
        let r = unsafe { self.swap.Present(1, DXGI_PRESENT(0)) };
        if r == DXGI_ERROR_DEVICE_REMOVED || r == DXGI_ERROR_DEVICE_RESET { self.lost = true; }
    }

    /// Start over with a new device for the same window.
    pub fn renew(&mut self, hwnd: HWND) -> Result<()> {
        // a window can only have one swap chain and one composition target: the old ones go first
        self.rtv = None;
        if let Some((dc, target, visual)) = self._dcomp.take() {
            unsafe { let _ = (visual.SetContent(None), target.SetRoot(None), dc.Commit()); }
        }
        unsafe { self.ctx.ClearState(); self.ctx.Flush(); }
        *self = Gfx::new(hwnd, self.size.0, self.size.1)?;
        Ok(())
    }
}

/// A compiled shader, from the last start if it is still the same one.
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    shader_cache::get(src, entry, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, || compile_now(src, entry, target))
}

/// Compile HLSL with the OS shader compiler (d3dcompiler_47.dll ships with Windows).
fn compile_now(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let entry_c = std::ffi::CString::new(entry).unwrap();
        let target_c = std::ffi::CString::new(target).unwrap();
        let r = D3DCompile(src.as_ptr() as _, src.len(), PCSTR(c"files.hlsl".as_ptr() as _), None, None,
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
