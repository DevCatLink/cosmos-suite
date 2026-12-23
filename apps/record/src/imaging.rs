//! CPU images (opaque BGRA8), crops, and PNG in/out through the Windows Imaging Component.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::core::{HSTRING, Interface, Result};

/// An opaque BGRA8 image, rows packed (stride = w * 4).
pub struct Bgra {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// A pixel rectangle: x, y, width, height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PxRect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }

impl Bgra {
    /// Copy out a region (clamped to the image).
    pub fn crop(&self, r: PxRect) -> Bgra {
        let x0 = r.x.min(self.w - 1);
        let y0 = r.y.min(self.h - 1);
        let w = r.w.clamp(1, self.w - x0);
        let h = r.h.clamp(1, self.h - y0);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in y0..y0 + h {
            let start = ((y * self.w + x0) * 4) as usize;
            px.extend_from_slice(&self.px[start..start + (w * 4) as usize]);
        }
        Bgra { w, h, px }
    }
}

fn factory() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

fn encode_png(img: &Bgra, stream: &IStream) -> Result<()> {
    unsafe {
        let f = factory()?;
        let enc = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.unwrap();
        frame.Initialize(None)?;
        frame.SetSize(img.w, img.h)?;
        // The PNG encoder may pick a different format than asked (e.g. 24bpp for 32bppBGR), and writing
        // 4-byte pixels into that gave striped, green images. Ask for BGRA (PNG supports it natively; our
        // pixels are opaque) and refuse anything else rather than writing garbage.
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        if fmt == GUID_WICPixelFormat32bppBGRA {
            frame.WritePixels(img.h, img.w * 4, &img.px)?;
        } else if fmt == GUID_WICPixelFormat24bppBGR {
            let mut rgb = Vec::with_capacity((img.w * img.h * 3) as usize);
            for p in img.px.chunks_exact(4) { rgb.extend_from_slice(&p[..3]); }
            frame.WritePixels(img.h, img.w * 3, &rgb)?;
        } else {
            return Err(windows::core::Error::empty());
        }
        frame.Commit()?;
        enc.Commit()
    }
}

pub fn save_png(img: &Bgra, path: &Path) -> Result<()> {
    let r = unsafe {
        let s = factory()?.CreateStream()?;
        s.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        s.cast().and_then(|s| encode_png(img, &s))
    };
    // a full disk: don't leave half a picture behind
    if r.is_err() { let _ = std::fs::remove_file(path); }
    r
}

/// PNG bytes (for the "PNG" clipboard format, which browsers and Office paste losslessly).
pub fn png_bytes(img: &Bgra) -> Option<Vec<u8>> {
    unsafe {
        let s = CreateStreamOnHGlobal(Default::default(), true).ok()?;
        encode_png(img, &s).ok()?;
        let mut stat = STATSTG::default();
        s.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        s.Seek(0, STREAM_SEEK_SET, None).ok()?;
        let mut out = vec![0u8; stat.cbSize as usize];
        let mut read = 0u32;
        s.Read(out.as_mut_ptr() as _, out.len() as u32, Some(&mut read)).ok().ok()?;
        out.truncate(read as usize);
        Some(out)
    }
}
