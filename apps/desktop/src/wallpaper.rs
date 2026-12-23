//! Optional wallpapers drawn by us in the WorkerW layer (behind the icons). The Windows wallpaper
//! stays the default and is never changed: ours just covers it while Cosmos Desktop runs.
//!
//! - One UI gradients: drawn procedurally with vertex-coloured meshes (no image in memory), once
//!   per size change; then the window is idle.
//! - Video: a muted, looping file played by the Media Foundation media engine straight into the
//!   window (hardware decode on the Adreno, no frames pass through our code). Paused while a
//!   window is maximized or full screen, and on battery if "Pause on battery" is on.

use egui::epaint::{Mesh, Vertex};
use egui::{Color32, Pos2, Rect, pos2};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{BSTR, implement};

pub const WM_VIDEO: u32 = WM_APP + 3;

pub const GRADIENTS: [&str; 5] = ["One UI Blue", "Midnight", "Aurora", "Horizon", "Deep sea"];

fn premul(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    let a = a.clamp(0.0, 1.0);
    Color32::from_rgba_premultiplied((r as f32 * a) as u8, (g as f32 * a) as u8, (b as f32 * a) as u8, (a * 255.0) as u8)
}

/// Vertical gradient through `stops` (position 0..1, colour).
fn vgrad(mesh: &mut Mesh, r: Rect, stops: &[(f32, Color32)]) {
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        let y0 = r.top() + r.height() * t0;
        let y1 = r.top() + r.height() * t1;
        let i = mesh.vertices.len() as u32;
        for (p, c) in [(pos2(r.left(), y0), c0), (pos2(r.right(), y0), c0), (pos2(r.right(), y1), c1), (pos2(r.left(), y1), c1)] {
            mesh.vertices.push(Vertex { pos: p, uv: egui::epaint::WHITE_UV, color: c });
        }
        mesh.indices.extend_from_slice(&[i, i + 1, i + 2, i, i + 2, i + 3]);
    }
}

/// Soft radial glow (colour at the centre fading to transparent).
fn glow(mesh: &mut Mesh, c: Pos2, rx: f32, ry: f32, col: (u8, u8, u8), a: f32) {
    const SEG: usize = 64;
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.35, 0.62), (0.7, 0.22), (1.0, 0.0)];
    let base = mesh.vertices.len() as u32;
    for (ri, (t, k)) in RINGS.iter().enumerate() {
        let n = if ri == 0 { 1 } else { SEG };
        for s in 0..n {
            let ang = s as f32 / SEG as f32 * std::f32::consts::TAU;
            let p = pos2(c.x + ang.cos() * rx * t, c.y + ang.sin() * ry * t);
            mesh.vertices.push(Vertex { pos: p, uv: egui::epaint::WHITE_UV, color: premul(col.0, col.1, col.2, a * k) });
        }
    }
    // centre fan
    for s in 0..SEG as u32 { mesh.indices.extend_from_slice(&[base, base + 1 + s, base + 1 + (s + 1) % SEG as u32]); }
    // ring strips
    for ring in 0..2u32 {
        let a0 = base + 1 + ring * SEG as u32;
        let a1 = a0 + SEG as u32;
        for s in 0..SEG as u32 {
            let n = (s + 1) % SEG as u32;
            mesh.indices.extend_from_slice(&[a0 + s, a1 + s, a1 + n, a0 + s, a1 + n, a0 + n]);
        }
    }
}

/// Paint gradient `style` into `r` (one monitor).
pub fn paint(painter: &egui::Painter, r: Rect, style: u8) {
    let mut m = Mesh::default();
    let (w, h) = (r.width(), r.height());
    let at = |x: f32, y: f32| pos2(r.left() + w * x, r.top() + h * y);
    let black = Color32::BLACK;
    match style {
        1 => {
            vgrad(&mut m, r, &[(0.0, black), (1.0, Color32::from_rgb(4, 8, 18))]);
            glow(&mut m, at(0.5, 1.15), w * 0.75, h * 0.5, (0x3e, 0x91, 0xff), 0.35);
        }
        2 => {
            vgrad(&mut m, r, &[(0.0, Color32::from_rgb(2, 4, 14)), (1.0, black)]);
            glow(&mut m, at(0.25, 0.3), w * 0.45, h * 0.55, (0x3e, 0x91, 0xff), 0.55);
            glow(&mut m, at(0.75, 0.55), w * 0.4, h * 0.5, (0x7a, 0x4d, 0xff), 0.45);
            glow(&mut m, at(0.55, 0.9), w * 0.5, h * 0.35, (0x1d, 0xd3, 0xc9), 0.3);
        }
        3 => {
            vgrad(&mut m, r, &[(0.0, black), (0.55, Color32::from_rgb(3, 10, 28)), (0.85, Color32::from_rgb(14, 52, 120)), (1.0, Color32::from_rgb(62, 145, 255))]);
            glow(&mut m, at(0.5, 1.0), w * 0.6, h * 0.22, (0xa9, 0xcc, 0xff), 0.35);
        }
        4 => {
            vgrad(&mut m, r, &[(0.0, Color32::from_rgb(8, 24, 52)), (0.6, Color32::from_rgb(2, 8, 22)), (1.0, black)]);
            glow(&mut m, at(0.8, 0.2), w * 0.3, w * 0.3, (0x3e, 0x91, 0xff), 0.3);
            glow(&mut m, at(0.15, 0.75), w * 0.22, w * 0.22, (0x1f, 0x5f, 0xd0), 0.25);
        }
        _ => {
            vgrad(&mut m, r, &[(0.0, black), (1.0, Color32::from_rgb(2, 6, 16))]);
            glow(&mut m, at(0.85, 0.85), w * 0.6, h * 0.75, (0x3e, 0x91, 0xff), 0.55);
            glow(&mut m, at(0.1, 0.05), w * 0.35, h * 0.4, (0x0f, 0x27, 0x47), 0.8);
        }
    }
    painter.add(egui::Shape::mesh(m));
}

// ---------------------------------------------------------------- video

#[implement(IMFMediaEngineNotify)]
struct Notify { hub: isize }

impl IMFMediaEngineNotify_Impl for Notify_Impl {
    fn EventNotify(&self, event: u32, _p1: usize, _p2: u32) -> windows::core::Result<()> {
        // called on a Media Foundation thread: hand the event to the desktop thread
        if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 || event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            unsafe { let _ = PostMessageW(Some(HWND(self.hub as _)), WM_VIDEO, WPARAM(event as usize), LPARAM(0)); }
        }
        Ok(())
    }
}

pub struct Video { engine: IMFMediaEngine, ex: Option<IMFMediaEngineEx>, pub paused: bool }

impl Video {
    pub fn new(hwnd: HWND, hub: HWND, path: &str) -> windows::core::Result<Self> {
        unsafe {
            MFStartup(0x0002_0070 /* MF_VERSION */, MFSTARTUP_LITE)?;
            let factory: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.unwrap();
            let notify: IMFMediaEngineNotify = Notify { hub: hub.0 as isize }.into();
            attrs.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            attrs.SetUINT64(&MF_MEDIA_ENGINE_PLAYBACK_HWND, hwnd.0 as u64)?;
            let engine = factory.CreateInstance(0, &attrs)?;
            engine.SetMuted(true)?;
            engine.SetLoop(true)?;
            engine.SetAutoPlay(true)?;
            engine.SetSource(&BSTR::from(path))?;
            let ex = windows::core::Interface::cast::<IMFMediaEngineEx>(&engine).ok();
            Ok(Video { engine, ex, paused: false })
        }
    }

    /// Fill the window ("cover"): crop the video's long side once its size is known.
    pub fn fit(&self, win: RECT) {
        let (mut vw, mut vh) = (0u32, 0u32);
        unsafe { let _ = self.engine.GetNativeVideoSize(Some(&mut vw), Some(&mut vh)); }
        let (ww, wh) = ((win.right - win.left).max(1) as f32, (win.bottom - win.top).max(1) as f32);
        let dst = RECT { left: 0, top: 0, right: ww as i32, bottom: wh as i32 };
        let src = if vw > 0 && vh > 0 {
            let (va, wa) = (vw as f32 / vh as f32, ww / wh);
            if va > wa { let k = wa / va; MFVideoNormalizedRect { left: (1.0 - k) / 2.0, top: 0.0, right: (1.0 + k) / 2.0, bottom: 1.0 } }
            else { let k = va / wa; MFVideoNormalizedRect { left: 0.0, top: (1.0 - k) / 2.0, right: 1.0, bottom: (1.0 + k) / 2.0 } }
        } else { MFVideoNormalizedRect { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0 } };
        let black = MFARGB { rgbBlue: 0, rgbGreen: 0, rgbRed: 0, rgbAlpha: 255 };
        if let Some(ex) = &self.ex { unsafe { let _ = ex.UpdateVideoStream(Some(&src), Some(&dst), Some(&black)); } }
    }

    pub fn set_paused(&mut self, paused: bool) {
        if paused == self.paused { return; }
        self.paused = paused;
        unsafe { let _ = if paused { self.engine.Pause() } else { self.engine.Play() }; }
    }
}

impl Drop for Video {
    fn drop(&mut self) { unsafe { let _ = self.engine.Shutdown(); } }
}
