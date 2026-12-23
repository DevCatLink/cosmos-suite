//! Image decoding with Windows Imaging Component (JPEG, PNG, HEIC with the codec, WebP, …):
//! scaled down while decoding, EXIF orientation applied, premultiplied RGBA out.
//! Runs on worker threads (COM initialised there).

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{HSTRING, w};

use crate::textures::Image;

thread_local! {
    static FACTORY: Option<IWICImagingFactory> = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() };
}

/// Decode a file so that it covers `max_w`×`max_h` (keeps aspect; never upscales).
pub fn load_file(path: &Path, max_w: u32, max_h: u32) -> Option<Image> {
    FACTORY.with(|f| {
        let f = f.as_ref()?;
        let dec = unsafe { f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, GENERIC_READ_ACCESS, WICDecodeMetadataCacheOnDemand) }.ok()?;
        decode(f, &dec, max_w, max_h)
    })
}

/// Decode an in-memory image (album art).
pub fn load_bytes(bytes: &[u8], max_w: u32, max_h: u32) -> Option<Image> {
    FACTORY.with(|f| {
        let f = f.as_ref()?;
        unsafe {
            let s = f.CreateStream().ok()?;
            s.InitializeFromMemory(bytes).ok()?;
            let dec = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            decode(f, &dec, max_w, max_h)
        }
    })
}

const GENERIC_READ_ACCESS: windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS = windows::Win32::Foundation::GENERIC_READ;

fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    unsafe {
        let Ok(q) = frame.GetMetadataQueryReader() else { return 1 };
        for path in [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")] {
            let mut v = PROPVARIANT::default();
            if q.GetMetadataByName(path, &mut v).is_ok() && let Ok(o) = u16::try_from(&v) { return o; }
        }
        1
    }
}

fn decode(f: &IWICImagingFactory, dec: &IWICBitmapDecoder, max_w: u32, max_h: u32) -> Option<Image> {
    unsafe {
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 { return None; }
        let orient = orientation(&frame);
        let swapped = matches!(orient, 5..=8);
        let (vw, vh) = if swapped { (h, w) } else { (w, h) };
        // "cover" scale: the smaller of the two ratios that still fills the box
        // (a very long, thin picture would become larger than the graphics chip allows)
        let s = (max_w as f32 / vw as f32).max(max_h as f32 / vh as f32).min(1.0).min(8192.0 / vw.max(vh) as f32);
        let (tw, th) = (((w as f32 * s).round() as u32).max(1), ((h as f32 * s).round() as u32).max(1));
        let mut src: IWICBitmapSource = frame.into();
        if (tw, th) != (w, h) {
            let sc = f.CreateBitmapScaler().ok()?;
            sc.Initialize(&src, tw, th, WICBitmapInterpolationModeHighQualityCubic).ok()?;
            src = sc.into();
        }
        if orient > 1 {
            let opt = match orient {
                2 => WICBitmapTransformFlipHorizontal,
                3 => WICBitmapTransformRotate180,
                4 => WICBitmapTransformFlipVertical,
                5 => WICBitmapTransformOptions(WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0),
                6 => WICBitmapTransformRotate90,
                7 => WICBitmapTransformOptions(WICBitmapTransformRotate270.0 | WICBitmapTransformFlipHorizontal.0),
                _ => WICBitmapTransformRotate270,
            };
            let rot = f.CreateBitmapFlipRotator().ok()?;
            rot.Initialize(&src, opt).ok()?;
            src = rot.into();
        }
        let conv = f.CreateFormatConverter().ok()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let (mut ow, mut oh) = (0u32, 0u32);
        conv.GetSize(&mut ow, &mut oh).ok()?;
        let mut rgba = vec![0u8; (ow * oh * 4) as usize];
        conv.CopyPixels(std::ptr::null(), ow * 4, &mut rgba).ok()?;
        Some(Image { w: ow, h: oh, rgba })
    }
}
