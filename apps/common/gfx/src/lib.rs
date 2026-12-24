//! Direct3D 11 for the Cosmos apps: the device, a window's swap chain, the egui painter and the
//! shader compiler with its cache.
//!
//! An app with one window uses `Gfx`; one with several windows shares a `Device` between them and
//! gives each a `Swap`. Whoever draws asks `lost()` after presenting and makes everything again when
//! Windows has taken the device away (driver update or restart). An idle app draws nothing and
//! wouldn't notice: `LossWatch` wakes it.

mod loss;
pub mod painter;
pub mod shader_cache;
mod target;

pub use loss::LossWatch;
pub use target::RenderTarget;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{E_FAIL, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, PCSTR, Result};

/// What an app needs from the device. The default is right for one that only draws its window.
#[derive(Clone, Copy, Default)]
pub struct Options {
    /// Media Foundation decodes or encodes on this device, from its own threads.
    pub video: bool,
    /// On a PC with two graphics chips take the fast one while it is plugged in.
    pub fast: bool,
    /// Only one frame waits for the screen: lowest delay and least memory for windows that redraw on input.
    pub low_latency: bool,
}

/// This process has lost a device before.
static LOST_ONCE: AtomicBool = AtomicBool::new(false);

/// The device, without a window. It can be made on another thread while the window opens.
#[derive(Clone)]
pub struct Device {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dxgi: IDXGIDevice,
    options: Options,
    pub factory: IDXGIFactory2,
    pub adapter_name: String,
    /// The graphics chip's own memory in bytes (0 or little when it shares the PC's).
    pub video_memory: u64,
}

impl Device {
    pub fn new(o: Options) -> Result<Device> {
        let mut made = Device::hardware(o);
        // after a loss the driver may still be on its way back: worth up to three seconds
        for _ in 0..if LOST_ONCE.load(Ordering::Relaxed) { 15 } else { 0 } {
            if made.is_ok() { break; }
            std::thread::sleep(std::time::Duration::from_millis(200));
            made = Device::hardware(o);
        }
        // without a working graphics driver Windows draws in software (WARP): slow, but it starts
        made.or_else(|e| Device::from(o, create(None, D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT)).map_err(|_| e))
    }

    /// `new` that fails without a working driver. For an app whose device was lost: right after a driver
    /// update there is none for a moment, and software drawing would then stay until the next start.
    pub fn hardware(o: Options) -> Result<Device> {
        let adapter = if o.fast { fast_adapter() } else { None };
        // an explicit adapter needs D3D_DRIVER_TYPE_UNKNOWN
        let kind = if adapter.is_some() { D3D_DRIVER_TYPE_UNKNOWN } else { D3D_DRIVER_TYPE_HARDWARE };
        let ui = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        let found = if o.video { create(adapter.as_ref(), kind, ui | D3D11_CREATE_DEVICE_VIDEO_SUPPORT) } else { create(adapter.as_ref(), kind, ui) };
        Device::from(o, found.or_else(|_| create(None, D3D_DRIVER_TYPE_HARDWARE, ui)))
    }

    fn from(o: Options, made: Result<(ID3D11Device, ID3D11DeviceContext)>) -> Result<Device> {
        let (device, ctx) = made?;
        if o.video && let Ok(mt) = device.cast::<ID3D11Multithread>() {
            let _ = unsafe { mt.SetMultithreadProtected(true) };
        }
        unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            if o.low_latency && let Ok(d) = dxgi.cast::<IDXGIDevice1>() { let _ = d.SetMaximumFrameLatency(1); }
            let adapter = dxgi.GetAdapter()?;
            let desc = adapter.GetDesc()?;
            let n = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
            Ok(Device {
                factory: adapter.GetParent()?, device, ctx, dxgi, options: o,
                adapter_name: String::from_utf16_lossy(&desc.Description[..n]), video_memory: desc.DedicatedVideoMemory as u64,
            })
        }
    }

    /// Windows took the device away (graphics driver updated, restarted or crashed, sometimes after
    /// standby): nothing made with it works any more, it has to be created again.
    pub fn lost(&self) -> bool {
        let lost = unsafe { self.device.GetDeviceRemovedReason() }.is_err();
        if lost { LOST_ONCE.store(true, Ordering::Relaxed); }
        lost
    }

    /// An image that doesn't change: premultiplied RGBA (`DXGI_FORMAT_R8G8B8A8_UNORM`) or BGRA.
    pub fn texture(&self, w: u32, h: u32, format: DXGI_FORMAT, px: &[u8]) -> Option<ID3D11ShaderResourceView> {
        if w == 0 || h == 0 || px.len() < w as usize * h as usize * 4 { return None; }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            ..Default::default()
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 };
        unsafe {
            let (mut tex, mut srv) = (None, None);
            self.device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).ok()?;
            let tex: ID3D11Texture2D = tex?;
            self.device.CreateShaderResourceView(&tex, None, Some(&mut srv)).ok()?;
            srv
        }
    }
}

fn create(adapter: Option<&IDXGIAdapter>, kind: D3D_DRIVER_TYPE, flags: D3D11_CREATE_DEVICE_FLAG) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1];
    let (mut device, mut ctx) = (None, None);
    unsafe { D3D11CreateDevice(adapter, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut ctx)) }?;
    device.zip(ctx).ok_or_else(|| E_FAIL.into())
}

/// The fast graphics chip of an x64 PC, which may have a second, slower one. None on battery: then
/// Windows picks, usually the chip that saves power. The ARM64 laptops only have one.
fn fast_adapter() -> Option<IDXGIAdapter> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    if !cfg!(target_arch = "x86_64") { return None; }
    let mut ps = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut ps) }.is_err() || ps.ACLineStatus == 0 { return None; }
    unsafe { CreateDXGIFactory1::<IDXGIFactory6>().and_then(|f| f.EnumAdapterByGpuPreference(0, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE)) }.ok()
}

/// What a window shows: its swap chain. `drop` it before you make another for the same window.
pub struct Swap {
    swap: IDXGISwapChain1,
    /// DirectComposition tree that shows the swap chain with per-pixel alpha (for Mica and Acrylic).
    dcomp: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>,
    rtv: Option<ID3D11RenderTargetView>,
    pub size: (u32, u32),
}

impl Swap {
    /// With premultiplied alpha: transparent pixels show what is behind the window.
    pub fn new(dev: &Device, hwnd: HWND, w: u32, h: u32) -> Result<Swap> {
        unsafe {
            let sd = DXGI_SWAP_CHAIN_DESC1 { SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..desc(w, h) };
            let swap = dev.factory.CreateSwapChainForComposition(&dev.device, &sd, None)?;
            let dc: IDCompositionDevice = DCompositionCreateDevice(&dev.dxgi)?;
            let target = dc.CreateTargetForHwnd(hwnd, true)?;
            let visual = dc.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dc.Commit()?;
            Swap::finish(dev, swap, Some((dc, target, visual)), w, h)
        }
    }

    /// Without see-through parts: Windows can show such a window without composing it first.
    pub fn opaque(dev: &Device, hwnd: HWND, w: u32, h: u32) -> Result<Swap> {
        unsafe {
            let mut sd = DXGI_SWAP_CHAIN_DESC1 { Scaling: DXGI_SCALING_NONE, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..desc(w, h) };
            let swap = dev.factory.CreateSwapChainForHwnd(&dev.device, hwnd, &sd, None, None).or_else(|_| {
                // older or simpler graphics layers only take the defaults
                (sd.Scaling, sd.AlphaMode) = (DXGI_SCALING_STRETCH, DXGI_ALPHA_MODE_UNSPECIFIED);
                dev.factory.CreateSwapChainForHwnd(&dev.device, hwnd, &sd, None, None)
            })?;
            let _ = dev.factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            Swap::finish(dev, swap, None, w, h)
        }
    }

    /// The same, but stretched while the window is being resized.
    fn stretched(dev: &Device, hwnd: HWND, w: u32, h: u32) -> Result<Swap> {
        unsafe {
            let sd = DXGI_SWAP_CHAIN_DESC1 { AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..desc(w, h) };
            let swap = dev.factory.CreateSwapChainForHwnd(&dev.device, hwnd, &sd, None, None)?;
            let _ = dev.factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER);
            Swap::finish(dev, swap, None, w, h)
        }
    }

    fn finish(dev: &Device, swap: IDXGISwapChain1, dcomp: Option<(IDCompositionDevice, IDCompositionTarget, IDCompositionVisual)>, w: u32, h: u32) -> Result<Swap> {
        let mut s = Swap { swap, dcomp, rtv: None, size: (w.max(1), h.max(1)) };
        s.make_rtv(dev)?;
        Ok(s)
    }

    fn make_rtv(&mut self, dev: &Device) -> Result<()> {
        unsafe {
            let back: ID3D11Texture2D = self.swap.GetBuffer(0)?;
            dev.device.CreateRenderTargetView(&back, None, Some(&mut self.rtv))
        }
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
        let _ = self.make_rtv(dev);
    }

    /// The back buffer; tried again when it couldn't be made after a resize.
    pub fn rtv(&mut self, dev: &Device) -> Option<ID3D11RenderTargetView> {
        if self.rtv.is_none() { let _ = self.make_rtv(dev); }
        self.rtv.clone()
    }

    /// Show the frame, `wait` for the screen's next picture or not. False when it wasn't shown.
    pub fn present(&self, wait: bool) -> bool { unsafe { self.swap.Present(wait as u32, DXGI_PRESENT(0)) }.is_ok() }
}

impl Drop for Swap {
    /// A window takes only one swap chain and one composition target at a time, and Windows lets go of
    /// them late unless it is told.
    fn drop(&mut self) {
        self.rtv = None;
        if let Some((dc, target, visual)) = self.dcomp.take() {
            unsafe { let _ = (visual.SetContent(None), target.SetRoot(None), dc.Commit()); }
        }
    }
}

fn desc(w: u32, h: u32) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: w.max(1), Height: h.max(1), Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        ..Default::default()
    }
}

/// Device and swap chain of an app with one window.
pub struct Gfx {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    /// True when the window can show through (premultiplied-alpha composition swap chain).
    pub translucent_ok: bool,
    pub size: (u32, u32),
    pub adapter_name: String,
    /// None only when `renew` failed: a window can't have two.
    swap: Option<Swap>,
    dev: Device,
    watch: Option<LossWatch>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl Gfx {
    pub fn new(o: Options, hwnd: HWND, w: u32, h: u32) -> Result<Gfx> { Gfx::with(Device::new(o)?, hwnd, w, h) }

    /// For a device that was made earlier.
    pub fn with(dev: Device, hwnd: HWND, w: u32, h: u32) -> Result<Gfx> {
        // Preferred: a composition swap chain, whose transparent pixels show the Windows 11 Mica or
        // Acrylic backdrop. Fallback: a plain one.
        let swap = Swap::new(&dev, hwnd, w, h).or_else(|_| Swap::stretched(&dev, hwnd, w, h))?;
        Ok(Gfx::from(dev, swap))
    }

    /// Never see-through: Windows can show the window without composing it.
    pub fn solid(o: Options, hwnd: HWND, w: u32, h: u32) -> Result<Gfx> {
        let dev = Device::new(o)?;
        let swap = Swap::stretched(&dev, hwnd, w, h)?;
        Ok(Gfx::from(dev, swap))
    }

    fn from(dev: Device, swap: Swap) -> Gfx {
        Gfx {
            device: dev.device.clone(), ctx: dev.ctx.clone(), translucent_ok: swap.dcomp.is_some(), size: swap.size,
            adapter_name: dev.adapter_name.clone(), swap: Some(swap), dev, watch: None, wake: None,
        }
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        let Some(s) = &mut self.swap else { return };
        s.resize(&self.dev, w, h);
        self.size = s.size;
    }

    /// None when there is nothing to draw on just now.
    pub fn backbuffer(&mut self) -> Option<ID3D11RenderTargetView> { self.swap.as_mut()?.rtv(&self.dev) }

    /// Show the frame on the screen's next picture. False when it wasn't shown.
    pub fn present(&self) -> bool { self.present_when(true) }

    /// Without `wait` the frame doesn't wait for the screen.
    pub fn present_when(&self, wait: bool) -> bool { self.swap.as_ref().is_some_and(|s| s.present(wait)) }

    /// See `Device::lost`.
    pub fn lost(&self) -> bool { self.swap.is_none() || self.dev.lost() }

    /// A new device and swap chain for the same window after `lost`. It fails while the driver is still
    /// being replaced: then try again a little later. Painter, textures and shaders have to be made
    /// again too.
    pub fn renew(&mut self, hwnd: HWND) -> Result<()> {
        self.release();
        let mut new = Gfx::again(self.dev.options, hwnd, self.size.0, self.size.1)?;
        if let Some(wake) = self.wake.take() { new.watch_with(wake); }
        *self = new;
        Ok(())
    }

    /// `new` for a window whose last device was lost and is dropped by now.
    pub fn again(o: Options, hwnd: HWND, w: u32, h: u32) -> Result<Gfx> { Gfx::with(Device::hardware(o)?, hwnd, w, h) }

    /// Let go of the window, so another `Gfx` can take it over. `lost` from then on.
    pub fn release(&mut self) {
        self.swap = None;
        unsafe { self.ctx.ClearState(); self.ctx.Flush(); }
    }

    /// Call `wake`, on any thread, when Windows takes the device away; see `LossWatch`.
    pub fn watch(&mut self, wake: impl Fn() + Send + Sync + 'static) { self.watch_with(Arc::new(wake)); }

    fn watch_with(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.watch = LossWatch::new(&self.device, wake.clone());
        self.wake = Some(wake);
    }
}

/// A compiled shader, from the last start if it is still the same one (see `shader_cache`). `name`
/// tells apart shaders that have the same entry point and target.
pub fn compile_named(name: &str, src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    let key = if name.is_empty() { entry.to_string() } else { format!("{name}-{entry}") };
    shader_cache::get(src, &key, target, D3DCOMPILE_OPTIMIZATION_LEVEL3, || compile_now(src, entry, target))
}

/// `compile_named` for an app whose entry points all have names of their own.
pub fn compile(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> { compile_named("", src, entry, target) }

/// Compile HLSL with Windows' own compiler (d3dcompiler_47.dll).
pub fn compile_now(src: &str, entry: &str, target: &str) -> std::result::Result<Vec<u8>, String> {
    let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) }.to_vec();
    let c = |s: &str| std::ffi::CString::new(s).map_err(|e| e.to_string());
    let (entry_c, target_c) = (c(entry)?, c(target)?);
    let (mut code, mut err) = (None, None);
    let r = unsafe {
        D3DCompile(src.as_ptr() as _, src.len(), windows::core::s!("cosmos.hlsl"), None, None,
            PCSTR(entry_c.as_ptr() as _), PCSTR(target_c.as_ptr() as _), D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &mut code, Some(&mut err))
    };
    match (r, code) {
        (Ok(()), Some(b)) => Ok(bytes(&b)),
        (r, _) => Err(format!("{entry}: {}", err.map(|b| String::from_utf8_lossy(&bytes(&b)).into_owned()).unwrap_or_else(|| format!("{r:?}")))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Rect, epaint, pos2};
    use windows::Win32::UI::WindowsAndMessaging::*;

    fn hidden_window() -> HWND {
        unsafe { CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, windows::core::w!("STATIC"), None, WS_OVERLAPPEDWINDOW, 0, 0, 320, 200, None, None, None, None) }.unwrap()
    }

    /// As after a driver reset: the same window gets a second device and swap chain.
    #[test]
    fn device_can_be_made_again() {
        let hwnd = hidden_window();
        let mut g = Gfx::new(Options { video: true, fast: true, low_latency: true }, hwnd, 320, 200).unwrap();
        assert!(!g.lost() && g.size == (320, 200) && !g.adapter_name.is_empty());
        g.resize(400, 300);
        assert!(g.size == (400, 300) && g.backbuffer().is_some());
        for _ in 0..3 {
            let old = g.device.clone();
            let see_through = g.translucent_ok;
            g.renew(hwnd).unwrap();
            assert!(g.device != old && !g.lost() && g.translucent_ok == see_through && g.backbuffer().is_some());
            assert!(painter::Painter::new(&g.device).is_ok());
            g.watch(|| panic!("nothing was lost"));
        }
        g.release();
        assert!(g.lost() && g.backbuffer().is_none() && !g.present());
        drop(g);
        unsafe { DestroyWindow(hwnd) }.unwrap();
    }

    /// The texture of a frame that couldn't be shown is there for the next one, a freed one isn't.
    #[test]
    fn textures_of_a_skipped_frame_are_kept() {
        let dev = Device::new(Options::default()).unwrap();
        let mut p = painter::Painter::new(&dev.device).unwrap();
        p.clear = [0.0, 0.0, 0.0, 1.0];
        let (tex, rtv) = target(&dev);
        let id = egui::TextureId::Managed(7);
        let mut delta = egui::TexturesDelta::default();
        let red = egui::ColorImage::filled([2, 2], Color32::RED);
        delta.set.entry(id).or_default().push(epaint::ImageDelta::full(red, egui::TextureOptions::NEAREST));
        let mut mesh = egui::Mesh::with_texture(id);
        mesh.add_rect_with_uv(Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 4.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let prims = [egui::ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: epaint::Primitive::Mesh(mesh) }];

        p.paint(&dev.ctx, None, (8, 8), 1.0, &prims, &mut delta);
        let mut free = egui::TexturesDelta::default();
        free.free.insert(id);
        p.paint(&dev.ctx, Some(&rtv), (8, 8), 1.0, &prims, &mut free);
        assert_eq!((pixel(&dev, &tex, 3, 2), pixel(&dev, &tex, 3, 6)), ([255, 0, 0, 255], [0, 0, 0, 255]));
        p.paint(&dev.ctx, Some(&rtv), (8, 8), 1.0, &prims, &mut Default::default());
        assert_eq!(pixel(&dev, &tex, 3, 2), [0, 0, 0, 255], "the freed texture is still drawn");
    }

    #[test]
    fn pictures_shared_between_windows() {
        let dev = Device::new(Options::default()).unwrap();
        let mut p = painter::Painter::new(&dev.device).unwrap();
        let (tex, rtv) = target(&dev);
        let user = painter::UserTextures::from([(5, dev.texture(1, 1, DXGI_FORMAT_B8G8R8A8_UNORM, &[255, 0, 0, 255]).unwrap())]);
        assert!(dev.texture(2, 2, DXGI_FORMAT_B8G8R8A8_UNORM, &[0; 15]).is_none(), "too few pixels");
        let mut mesh = egui::Mesh::with_texture(egui::TextureId::User(5));
        mesh.add_rect_with_uv(Rect::from_min_max(pos2(0.0, 0.0), pos2(8.0, 8.0)), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let prims = [egui::ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: epaint::Primitive::Mesh(mesh) }];
        p.paint_shared(&dev.ctx, Some(&rtv), (8, 8), 1.0, &prims, &mut Default::default(), &user);
        assert_eq!(pixel(&dev, &tex, 4, 4), [0, 0, 255, 255]);
        // over what is there: the clear colour doesn't come back
        p.paint_over(&dev.ctx, Some(&rtv), (8, 8), 1.0, &[], &mut Default::default());
        assert_eq!(pixel(&dev, &tex, 4, 4), [0, 0, 255, 255]);
    }

    #[test]
    fn a_broken_shader_says_why() {
        let e = compile_now("float4 ps() : SV_Target { return nothing; }", "ps", "ps_4_0").unwrap_err();
        assert!(e.starts_with("ps: ") && e.len() > 5, "{e}");
    }

    fn target(dev: &Device) -> (ID3D11Texture2D, ID3D11RenderTargetView) {
        let d = D3D11_TEXTURE2D_DESC {
            Width: 8, Height: 8, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default()
        };
        let (mut t, mut rtv) = (None, None);
        unsafe {
            dev.device.CreateTexture2D(&d, None, Some(&mut t)).unwrap();
            dev.device.CreateRenderTargetView(t.as_ref().unwrap(), None, Some(&mut rtv)).unwrap();
        }
        (t.unwrap(), rtv.unwrap())
    }

    fn pixel(dev: &Device, tex: &ID3D11Texture2D, x: usize, y: usize) -> [u8; 4] {
        let d = D3D11_TEXTURE2D_DESC {
            Width: 8, Height: 8, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..Default::default()
        };
        unsafe {
            let mut t = None;
            dev.device.CreateTexture2D(&d, None, Some(&mut t)).unwrap();
            let t = t.unwrap();
            dev.ctx.CopyResource(&t, tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            dev.ctx.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let p = (m.pData as *const u8).add(y * m.RowPitch as usize + x * 4);
            let px = [*p, *p.add(1), *p.add(2), *p.add(3)];
            dev.ctx.Unmap(&t, 0);
            px
        }
    }
}
