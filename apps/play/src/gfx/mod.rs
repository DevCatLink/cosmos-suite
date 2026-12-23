//! Direct3D 11 device (with video support, shared with the Media Foundation decoder) and a
//! low-latency HWND swap chain: FLIP_DISCARD, frame-latency waitable object with a maximum
//! latency of 1 frame, and ALLOW_TEARING when the system supports it (used when V-Sync is off).
//! No DirectComposition here: Cosmos Play is true black anyway, and a plain flip-model HWND swap
//! chain is what can go to independent flip / tearing in full screen.

pub mod painter;
pub mod video;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::core::{HRESULT, Interface, PCSTR, Result};

pub struct Gfx {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    /// None only while `release`d.
    swap: Option<IDXGISwapChain2>,
    waitable: HANDLE,
    flags: DXGI_SWAP_CHAIN_FLAG,
    pub tearing_ok: bool,
    rtv: Option<ID3D11RenderTargetView>,
    pub size: (u32, u32),
    pub adapter_name: String,
    /// The graphics driver was restarted or updated: nothing can be drawn until everything is made again.
    pub lost: bool,
}

// The device is free-threaded (multithread protection on); the context is only used on the UI thread.
unsafe impl Send for Gfx {}

impl Gfx {
    pub fn new(hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        unsafe {
            let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
            let mut device = None;
            let mut ctx = None;
            let (pref, kind) = preferred_adapter();
            // VIDEO_SUPPORT: the hardware decoder runs on this same device (zero-copy frames)
            D3D11CreateDevice(pref.as_ref(), kind, HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT, Some(&levels),
                D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx))?;
            let device: ID3D11Device = device.unwrap();
            let ctx: ID3D11DeviceContext = ctx.unwrap();
            // Media Foundation uses the device from its own threads
            if let Ok(mt) = ctx.cast::<ID3D11Multithread>() { let _ = mt.SetMultithreadProtected(true); }
            let dxgi_dev: IDXGIDevice = device.cast()?;
            let adapter = dxgi_dev.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            let adapter_name = String::from_utf16_lossy(&desc.Description[..n]);
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let tearing_ok = factory.cast::<IDXGIFactory5>().ok().is_some_and(|f5| {
                let mut allow = windows::core::BOOL(0);
                f5.CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING, &mut allow as *mut _ as _, 4).is_ok() && allow.as_bool()
            });
            let mut flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0;
            if tearing_ok { flags |= DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0; }
            let sd = DXGI_SWAP_CHAIN_DESC1 {
                Width: width.max(1),
                Height: height.max(1),
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_NONE,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                Flags: flags as u32,
            };
            let swap1 = factory.CreateSwapChainForHwnd(&device, hwnd, &sd, None, None)?;
            let _ = factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            let swap: IDXGISwapChain2 = swap1.cast()?;
            let _ = swap.SetMaximumFrameLatency(1);
            let waitable = swap.GetFrameLatencyWaitableObject();
            let mut g = Gfx { device, ctx, swap: Some(swap), waitable, flags: DXGI_SWAP_CHAIN_FLAG(flags), tearing_ok, rtv: None,
                size: (width.max(1), height.max(1)), adapter_name, lost: false };
            g.create_rtv()?;
            Ok(g)
        }
    }

    /// Let go of the window (it can have only one swap chain) before a new `Gfx` is made for it.
    pub fn release(&mut self) {
        self.rtv = None;
        unsafe {
            self.ctx.ClearState();
            self.ctx.Flush();
            if self.swap.take().is_some() { let _ = CloseHandle(self.waitable); }
        }
    }

    fn create_rtv(&mut self) -> Result<()> {
        let Some(swap) = &self.swap else { return Ok(()) };
        unsafe {
            let back: ID3D11Texture2D = swap.GetBuffer(0)?;
            let mut rtv = None;
            self.device.CreateRenderTargetView(&back, None, Some(&mut rtv))?;
            self.rtv = rtv;
        }
        Ok(())
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let (w, h) = (w.max(1), h.max(1));
        if (w, h) == self.size { return; }
        self.rtv = None;
        unsafe {
            self.ctx.OMSetRenderTargets(None, None);
            self.ctx.ClearState();
            self.ctx.Flush();
            let r = self.swap.as_ref().map(|s| s.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, self.flags));
            match r { Some(Ok(())) => self.size = (w, h), Some(Err(e)) => self.check(e.code()), None => {} }
        }
        let _ = self.create_rtv();
    }

    pub fn backbuffer(&self) -> Option<&ID3D11RenderTargetView> { self.rtv.as_ref() }

    /// Block until the swap chain can take a new frame (≤ `ms`). With a frame latency of 1 this
    /// is what keeps the newest decoded frame on screen instead of a queue of old ones.
    pub fn wait(&self, ms: u32) -> bool {
        self.swap.is_some() && unsafe { WaitForSingleObjectEx(self.waitable, ms, true) == WAIT_OBJECT_0 }
    }

    /// `vsync` false → present immediately (tearing allowed when supported).
    pub fn present(&mut self, vsync: bool) {
        let Some(swap) = &self.swap else { return };
        let r = unsafe {
            if vsync || !self.tearing_ok { swap.Present(vsync as u32, DXGI_PRESENT(0)) } else { swap.Present(0, DXGI_PRESENT_ALLOW_TEARING) }
        };
        self.check(r);
    }

    fn check(&mut self, r: HRESULT) {
        if r == DXGI_ERROR_DEVICE_REMOVED || r == DXGI_ERROR_DEVICE_RESET { self.lost = true; }
    }
}

/// Compile HLSL at runtime with the OS shader compiler (d3dcompiler_47.dll ships with Windows).
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    unsafe {
        let mut code = None;
        let mut err = None;
        let entry_c = std::ffi::CString::new(entry).unwrap();
        let target_c = std::ffi::CString::new(target).unwrap();
        let r = D3DCompile(src.as_ptr() as _, src.len(), PCSTR(b"galaxy.hlsl\0".as_ptr()), None, None,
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

/// Which GPU to create the device on. x64 builds on AC power ask DXGI for the high-performance
/// GPU (the discrete card on a PC that also has an iGPU), so rendering and the video engine run
/// on the fast one; on the desktop's Ryzen 7 5700X3D (no iGPU) that is the RX 7900 GRE either way.
/// ARM64 laptops have one GPU and keep Windows' default, exactly as before.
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
