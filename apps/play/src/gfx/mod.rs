//! Direct3D 11 device (with video support, shared with the Media Foundation decoder) and a
//! low-latency HWND swap chain: FLIP_DISCARD, frame-latency waitable object with a maximum
//! latency of 1 frame, and ALLOW_TEARING when the system supports it (used when V-Sync is off).
//! No DirectComposition here: Cosmos Play is true black anyway, and a plain flip-model HWND swap
//! chain is what can go to independent flip / tearing in full screen.

pub mod video;

use galaxy_gfx::{Device, LossWatch, Options};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::core::{Interface, Result};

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
    _watch: Option<LossWatch>,
}

// The device is free-threaded (multithread protection on); the context is only used on the UI thread.
unsafe impl Send for Gfx {}

impl Gfx {
    pub fn new(hwnd: HWND, width: u32, height: u32) -> Result<Self> {
        // `video`: the hardware decoder runs on this same device (zero-copy frames)
        let Device { device, ctx, factory, adapter_name, .. } = Device::hardware(Options { video: true, fast: true, low_latency: false })?;
        let watch = LossWatch::new(&device, std::sync::Arc::new(crate::wake));
        unsafe {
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
                size: (width.max(1), height.max(1)), adapter_name, _watch: watch };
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
            if self.swap.as_ref().is_some_and(|s| s.ResizeBuffers(0, w, h, DXGI_FORMAT_UNKNOWN, self.flags).is_ok()) { self.size = (w, h); }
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
    pub fn present(&self, vsync: bool) {
        let Some(swap) = &self.swap else { return };
        let _ = unsafe {
            if vsync || !self.tearing_ok { swap.Present(vsync as u32, DXGI_PRESENT(0)) } else { swap.Present(0, DXGI_PRESENT_ALLOW_TEARING) }
        };
    }

    /// The graphics driver was restarted or updated: nothing can be drawn until everything is made again.
    pub fn lost(&self) -> bool { self.swap.is_none() || unsafe { self.device.GetDeviceRemovedReason() }.is_err() }
}
