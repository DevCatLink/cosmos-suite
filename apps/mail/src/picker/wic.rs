//! Windows Imaging Component helpers shared by the picker and Cosmos Gallery:
//! fast scaled decode (JPEG decodes at 1/2, 1/4 or 1/8 size inside the codec), EXIF orientation,
//! thumbnail JPEG encode, and Windows shell thumbnails (fallback for videos and formats without a codec).
//! All pixels are premultiplied BGRA (`Bitmap`). Callers must have COM initialised on their thread.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface, Result};

/// Premultiplied BGRA pixels, tightly packed.
pub struct Bitmap { pub px: Vec<u8>, pub w: u32, pub h: u32 }

impl Bitmap {
    /// RGBA copy for egui (`ColorImage::from_rgba_premultiplied`).
    pub fn to_rgba(&self) -> Vec<u8> {
        let mut v = self.px.clone();
        for p in v.chunks_exact_mut(4) { p.swap(0, 2); }
        v
    }
}

thread_local! {
    static FACTORY: Option<IWICImagingFactory> = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok() };
}

pub fn factory() -> Result<IWICImagingFactory> {
    FACTORY.with(|f| f.clone()).ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
}

pub fn open_file(path: &Path) -> Result<IWICBitmapDecoder> {
    unsafe {
        factory()?.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None,
            windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)
    }
}

/// Decoder over bytes in memory (e.g. the JPEG preview embedded in a RAW file).
/// The bytes must outlive the decoder and everything decoded from it.
pub fn open_memory(bytes: &[u8]) -> Result<IWICBitmapDecoder> {
    unsafe {
        let f = factory()?;
        let s = f.CreateStream()?;
        s.InitializeFromMemory(bytes)?;
        f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
    }
}

/// EXIF orientation (1..=8, 1 = upright) from the frame's metadata, if the format carries one.
pub fn orientation(frame: &IWICBitmapFrameDecode) -> u32 {
    unsafe {
        let Ok(q) = frame.GetMetadataQueryReader() else { return 1 };
        for name in ["/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"] {
            let mut pv = PROPVARIANT::default();
            if q.GetMetadataByName(&HSTRING::from(name), &mut pv).is_ok() {
                let v = u16::try_from(&pv).unwrap_or(1) as u32;
                if (1..=8).contains(&v) { return v; }
            }
        }
        1
    }
}

/// Quarter turns clockwise and horizontal mirror needed to show an EXIF orientation upright.
pub fn orient_parts(o: u32) -> (u32, bool) {
    match o { 2 => (0, true), 3 => (2, false), 4 => (2, true), 5 => (1, true), 6 => (1, false), 7 => (3, true), 8 => (3, false), _ => (0, false) }
}

fn transform_of(o: u32) -> WICBitmapTransformOptions {
    let (q, flip) = orient_parts(o);
    let r = match q { 1 => WICBitmapTransformRotate90, 2 => WICBitmapTransformRotate180, 3 => WICBitmapTransformRotate270, _ => WICBitmapTransformRotate0 };
    if flip { WICBitmapTransformOptions(r.0 | WICBitmapTransformFlipHorizontal.0) } else { r }
}

fn bits_per_pixel(f: &IWICImagingFactory, fmt: &GUID) -> Option<u32> {
    unsafe { f.CreateComponentInfo(fmt).ok()?.cast::<IWICPixelFormatInfo>().ok()?.GetBitsPerPixel().ok() }
}

/// Let the codec itself decode at a reduced size (JPEG: DCT scaling, 5-20x faster than a full decode).
/// Returns None when the codec can't or the gain is small.
fn codec_scaled(f: &IWICImagingFactory, frame: &IWICBitmapFrameDecode, w: u32, h: u32, tw: u32, th: u32) -> Option<IWICBitmapSource> {
    unsafe {
        let t: IWICBitmapSourceTransform = frame.cast().ok()?;
        // largest power-of-two reduction that still covers the target size
        let mut best = None;
        for d in [8u32, 4, 2] {
            let (rw, rh) = (w.div_ceil(d), h.div_ceil(d));
            if rw < tw || rh < th { continue; }
            let (mut cw, mut ch) = (rw, rh);
            if t.GetClosestSize(&mut cw, &mut ch).is_ok() && cw >= tw && ch >= th && cw < w { best = Some((cw, ch)); break; }
        }
        let (cw, ch) = best?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        t.GetClosestPixelFormat(&mut fmt).ok()?;
        let bpp = bits_per_pixel(f, &fmt)?;
        let stride = (cw * bpp).div_ceil(8).next_multiple_of(4);
        let mut buf = vec![0u8; (stride * ch) as usize];
        t.CopyPixels(std::ptr::null(), cw, ch, &fmt, WICBitmapTransformRotate0, stride, &mut buf).ok()?;
        f.CreateBitmapFromMemory(cw, ch, &fmt, stride, &buf).ok()?.cast().ok()
    }
}

/// Decode `frame` so its short side is about `short` px (never upscaled) and its long side at most
/// `max_long`; `orient` (EXIF 1..=8) is applied to the pixels when not 1.
pub fn decode(frame: &IWICBitmapFrameDecode, short: u32, max_long: u32, orient: u32) -> Result<Bitmap> {
    unsafe {
        let f = factory()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 { return Err(windows::Win32::Foundation::E_FAIL.into()); }
        let s = (short as f64 / w.min(h) as f64).min(max_long as f64 / w.max(h) as f64).min(1.0);
        let (tw, th) = (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1));
        let mut src: IWICBitmapSource = frame.cast()?;
        if s < 0.5 {
            if let Some(scaled) = codec_scaled(&f, frame, w, h, tw, th) { src = scaled; }
        }
        let (mut sw, mut sh) = (0u32, 0u32);
        src.GetSize(&mut sw, &mut sh)?;
        if (sw, sh) != (tw, th) {
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&src, tw, th, WICBitmapInterpolationModeFant)?;
            src = sc.cast()?;
        }
        let conv = f.CreateFormatConverter()?;
        conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut src: IWICBitmapSource = conv.cast()?;
        let (mut ow, mut oh) = (tw, th);
        if orient != 1 {
            let r = f.CreateBitmapFlipRotator()?;
            r.Initialize(&src, transform_of(orient))?;
            if orient_parts(orient).0 % 2 == 1 { (ow, oh) = (th, tw); }
            src = r.cast()?;
        }
        let mut px = vec![0u8; (ow * oh * 4) as usize];
        src.CopyPixels(std::ptr::null(), ow * 4, &mut px)?;
        Ok(Bitmap { px, w: ow, h: oh })
    }
}

/// Open + decode in one go: the thumbnail of a still image file, upright.
pub fn thumbnail_of_file(path: &Path, short: u32) -> Result<Bitmap> {
    unsafe {
        let d = open_file(path)?;
        let fr = d.GetFrame(0)?;
        let o = orientation(&fr);
        decode(&fr, short, short * 4, o)
    }
}

/// Size of the first frame of an image file (cheap: headers only).
pub fn image_size(path: &Path) -> Option<(u32, u32)> {
    unsafe {
        let fr = open_file(path).ok()?.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        fr.GetSize(&mut w, &mut h).ok()?;
        Some((w, h))
    }
}

/// Save a bitmap as a JPEG (quality ~0.9, WIC default). Written to a temp file and renamed into place.
pub fn save_jpeg(path: &Path, bmp: &Bitmap) -> Result<()> {
    unsafe {
        let f = factory()?;
        if let Some(d) = path.parent() { let _ = std::fs::create_dir_all(d); }
        let tmp = path.with_extension("part");
        {
            let stream = f.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(tmp.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
            let enc = f.CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            let mut props = None;
            enc.CreateNewFrame(&mut frame, &mut props)?;
            let frame = frame.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
            frame.Initialize(props.as_ref())?;
            frame.SetSize(bmp.w, bmp.h)?;
            let mut fmt = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut fmt)?;
            let src = f.CreateBitmapFromMemory(bmp.w, bmp.h, &GUID_WICPixelFormat32bppPBGRA, bmp.w * 4, &bmp.px)?;
            // WriteSource converts PBGRA -> BGR; flatten transparency onto black first is implicit
            let conv = f.CreateFormatConverter()?;
            conv.Initialize(&src, &fmt, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            frame.WriteSource(&conv, std::ptr::null())?;
            frame.Commit()?;
            enc.Commit()?;
        }
        std::fs::rename(&tmp, path).map_err(|_| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))
    }
}

/// Windows shell thumbnail (Explorer's own thumbnail cache; covers videos, HEIC, RAW with codecs…).
pub fn shell_thumbnail(path: &Path, size: u32) -> Result<Bitmap> {
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::*;
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        let hbmp = item.GetImage(SIZE { cx: size as i32, cy: size as i32 }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK)?;
        let mut bm = BITMAP::default();
        let ok = GetObjectW(hbmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) != 0;
        let (w, h) = (bm.bmWidth.max(0) as u32, bm.bmHeight.unsigned_abs());
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut got = 0;
        if ok && w > 0 && h > 0 {
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w as i32, biHeight: -(h as i32),
                biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() };
            let dc = CreateCompatibleDC(None);
            got = GetDIBits(dc, hbmp, 0, h, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
            let _ = DeleteDC(dc);
        }
        let _ = DeleteObject(hbmp.into());
        if got == 0 { return Err(windows::Win32::Foundation::E_FAIL.into()); }
        // many shell thumbnails come without alpha: make them opaque
        if px.chunks_exact(4).all(|p| p[3] == 0) { for p in px.chunks_exact_mut(4) { p[3] = 255; } }
        Ok(Bitmap { px, w, h })
    }
}
