//! CPU images (opaque BGRA8), crops, and PNG in/out through the Windows Imaging Component.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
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
    pub fn full(&self) -> PxRect { PxRect { x: 0, y: 0, w: self.w, h: self.h } }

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

    /// Bilinear upscale by an integer factor. Windows OCR reads small UI text (9–12 px tall at
    /// 100–150 % scaling) much better at twice the size.
    pub fn upscale(&self, f: u32) -> Bgra {
        if f <= 1 { return Bgra { w: self.w, h: self.h, px: self.px.clone() }; }
        let (w, h) = (self.w * f, self.h * f);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let sx = (self.w - 1).max(1) as f32 / (w - 1).max(1) as f32;
        let sy = (self.h - 1).max(1) as f32 / (h - 1).max(1) as f32;
        for y in 0..h {
            let fy = y as f32 * sy;
            let y0 = fy as u32;
            let y1 = (y0 + 1).min(self.h - 1);
            let ty = fy - y0 as f32;
            for x in 0..w {
                let fx = x as f32 * sx;
                let x0 = fx as u32;
                let x1 = (x0 + 1).min(self.w - 1);
                let tx = fx - x0 as f32;
                let o = ((y * w + x) * 4) as usize;
                for c in 0..3 {
                    let p = |xx: u32, yy: u32| self.px[((yy * self.w + xx) * 4) as usize + c] as f32;
                    let top = p(x0, y0) + (p(x1, y0) - p(x0, y0)) * tx;
                    let bot = p(x0, y1) + (p(x1, y1) - p(x0, y1)) * tx;
                    px[o + c] = (top + (bot - top) * ty + 0.5) as u8;
                }
                px[o + 3] = 255;
            }
        }
        Bgra { w, h, px }
    }

    /// Box-filter shrink by an integer factor (pictures larger than the OCR engine accepts).
    pub fn downscale(&self, f: u32) -> Bgra {
        let (w, h) = ((self.w / f).max(1), (self.h / f).max(1));
        let mut px = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 3];
                for yy in y * f..((y + 1) * f).min(self.h) {
                    for xx in x * f..((x + 1) * f).min(self.w) {
                        let o = ((yy * self.w + xx) * 4) as usize;
                        for (a, p) in acc.iter_mut().zip(&self.px[o..o + 3]) { *a += *p as u32; }
                    }
                }
                let o = ((y * w + x) * 4) as usize;
                for c in 0..3 { px[o + c] = (acc[c] / (f * f)) as u8; }
            }
        }
        Bgra { w, h, px }
    }

    /// Luma (for the QR finder).
    pub fn grey(&self) -> Vec<u8> {
        self.px.chunks_exact(4).map(|p| ((p[2] as u32 * 77 + p[1] as u32 * 150 + p[0] as u32 * 29) >> 8) as u8).collect()
    }
}

fn factory() -> Result<IWICImagingFactory> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}

/// Load an image file (`--image`), flattened onto white so dark text on a transparent PNG stays
/// readable, and limited to `max` pixels on the long side.
pub fn load(path: &Path, max: u32) -> Result<Bgra> {
    unsafe {
        let f = factory()?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ_ACCESS, WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        let mut src: IWICBitmapSource = frame.into();
        let long = w.max(h);
        if long > max {
            let s = f.CreateBitmapScaler()?;
            let (nw, nh) = (((w as u64 * max as u64) / long as u64).max(1) as u32, ((h as u64 * max as u64) / long as u64).max(1) as u32);
            s.Initialize(&src, nw, nh, WICBitmapInterpolationModeHighQualityCubic)?;
            (w, h) = (nw, nh);
            src = s.into();
        }
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
        // premultiplied → over white
        for p in px.chunks_exact_mut(4) {
            let inv = 255 - p[3] as u32;
            for c in &mut p[..3] { *c = (*c as u32 + inv).min(255) as u8; }
            p[3] = 255;
        }
        Ok(Bgra { w, h, px })
    }
}

const GENERIC_READ_ACCESS: windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS = windows::Win32::Foundation::GENERIC_READ;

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

/// Save as PNG. A picture that could not be written completely (full disk) is removed again.
pub fn save_png(img: &Bgra, path: &Path) -> Result<()> {
    let write = || unsafe {
        let s = factory()?.CreateStream()?;
        s.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        encode_png(img, &s.cast()?)
    };
    let r = write();
    if r.is_err() { let _ = std::fs::remove_file(path); }
    r
}

/// PNG bytes (for the "PNG" clipboard format, which browsers and Office paste losslessly).
pub fn png_bytes(img: &Bgra) -> Option<Vec<u8>> {
    unsafe {
        let s = crate::sys::mem_stream()?;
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
