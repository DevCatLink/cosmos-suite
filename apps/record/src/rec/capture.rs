//! Windows.Graphics.Capture on the recording device: a whole display or one window. Frames stay
//! on the GPU; the free-threaded frame pool signals an event and the record thread pulls frames.
//! Windows only delivers a frame when something on screen changed, so a still screen costs nothing.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::*;
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface};

use super::device::RecDevice;

/// Frames kept by the pool. Three: one being composed, one held as "last frame" (webcam and
/// ripples redraw over it), one for Windows to fill.
const BUFFERS: i32 = 3;

pub struct Capture {
    d3d: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    _item: GraphicsCaptureItem,
    pub size: (u32, u32),
    /// The window was closed (window capture): the recording ends.
    pub closed: Arc<AtomicBool>,
    /// What this Windows build let us do (reported in perf.jsonl and Settings).
    pub border_hidden: bool,
}

pub struct Frame {
    pub frame: Direct3D11CaptureFrame,
    pub tex: ID3D11Texture2D,
    /// SystemRelativeTime: QPC in 100 ns.
    pub time: i64,
    /// Valid content (a window may be smaller than the pool texture while it is being resized).
    pub content: (u32, u32),
}

fn item_for(target: &super::Target) -> windows::core::Result<GraphicsCaptureItem> {
    let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    unsafe {
        match target {
            super::Target::Window(h) => interop.CreateForWindow(HWND(*h as _)),
            super::Target::Monitor(m) | super::Target::Region { mon: m, .. } => interop.CreateForMonitor(HMONITOR(*m as _)),
        }
    }
}

/// The shortest time between two captured frames. Half a picture, not a whole one: Windows only hands
/// out whole screen refreshes, so 1/60 s would lose frames on a 60 Hz screen (a refresh that comes a
/// hair early) and give only 48 per second at 144 Hz. The recorder picks its own beat from these.
fn min_interval(fps: u32) -> i64 { 5_000_000 / fps.max(1) as i64 }

impl Capture {
    pub fn new(dev: &RecDevice, target: &super::Target, frame_event: HANDLE, cursor: bool, hide_border: bool, fps: u32) -> Result<Self, String> {
        let e = |r: windows::core::Error| format!("Screen capture: {} (0x{:08X})", r.message(), r.code().0);
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) { return Err("Screen capture is not supported on this Windows build.".into()); }
        let item = item_for(target).map_err(e)?;
        let d3d: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dev.dxgi) }.map_err(e)?.cast().map_err(e)?;
        let size = item.Size().map_err(e)?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, size).map_err(e)?;
        let ev = frame_event.0 as isize;
        pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
            unsafe { let _ = SetEvent(HANDLE(ev as _)); }
            Ok(())
        })).map_err(e)?;
        let closed = Arc::new(AtomicBool::new(false));
        let c2 = closed.clone();
        item.Closed(&TypedEventHandler::<GraphicsCaptureItem, IInspectable>::new(move |_, _| {
            c2.store(true, Ordering::SeqCst);
            unsafe { let _ = SetEvent(HANDLE(ev as _)); }
            Ok(())
        })).map_err(e)?;
        let session = pool.CreateCaptureSession(&item).map_err(e)?;
        let _ = session.SetIsCursorCaptureEnabled(cursor);
        let mut border_hidden = false;
        if hide_border {
            // Windows 11: an unpackaged app is granted borderless capture; the request makes it explicit.
            if let Ok(op) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) { let _ = op.join(); }
            border_hidden = session.SetIsBorderRequired(false).is_ok();
        }
        // Windows 11: let Windows itself skip frames faster than we encode (less GPU copying).
        let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan { duration: min_interval(fps) });
        if matches!(target, super::Target::Window(_)) { let _ = session.SetIncludeSecondaryWindows(true); }
        session.StartCapture().map_err(e)?;
        Ok(Capture { d3d, pool, session, _item: item, size: (size.Width.max(1) as u32, size.Height.max(1) as u32), closed, border_hidden })
    }

    /// Change the frame-rate hint while recording (battery: drop to 30 fps).
    pub fn set_fps(&self, fps: u32) {
        let _ = self.session.SetMinUpdateInterval(windows::Foundation::TimeSpan { duration: min_interval(fps) });
    }

    /// Show or hide the mouse pointer from the next frame on.
    pub fn set_cursor(&self, on: bool) { let _ = self.session.SetIsCursorCaptureEnabled(on); }

    /// The newest frame, if any arrived; `skipped` counts older ones that were never encoded.
    /// Returns (frame, pool_recreated).
    pub fn latest(&mut self, skipped: &mut u64) -> (Option<Frame>, bool) {
        let mut newest = None;
        while let Ok(f) = self.pool.TryGetNextFrame() {
            if newest.is_some() { *skipped += 1; }
            newest = Some(f);
        }
        let Some(frame) = newest else { return (None, false) };
        let content = frame.ContentSize().map(|s| (s.Width.max(1) as u32, s.Height.max(1) as u32)).unwrap_or(self.size);
        let mut recreated = false;
        if content != self.size {
            // a resized window: new pool size for the next frames (this one is still valid)
            let sz = SizeInt32 { Width: content.0 as i32, Height: content.1 as i32 };
            if self.pool.Recreate(&self.d3d, DirectXPixelFormat::B8G8R8A8UIntNormalized, BUFFERS, sz).is_ok() {
                self.size = content;
                recreated = true;
            }
        }
        let time = frame.SystemRelativeTime().map(|t| t.duration).unwrap_or_else(|_| crate::sys::qpc_100ns());
        let tex = frame.Surface().ok()
            .and_then(|s| s.cast::<IDirect3DDxgiInterfaceAccess>().ok())
            .and_then(|a| unsafe { a.GetInterface::<ID3D11Texture2D>() }.ok());
        let Some(tex) = tex else { return (None, recreated) };
        (Some(Frame { frame, tex, time, content }), recreated)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

impl Drop for Frame {
    fn drop(&mut self) { let _ = self.frame.Close(); }
}
