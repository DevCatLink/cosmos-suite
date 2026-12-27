//! Photo decoding (runs on worker threads).
//!
//! Raw (Samsung SRW, DNG and everything else rawloader knows): rawloader gives the Bayer mosaic,
//! black/white levels, as-shot white balance and the camera colour matrix; the GPU demosaics.
//! If rawloader can't read a raw file, Windows' Raw Image Extension (WIC) develops it instead,
//! and as a last resort the camera's embedded JPEG preview is used.
//! JPEG / PNG / TIFF / HEIC / WebP / BMP go through WIC with EXIF orientation.

use std::path::Path;

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{BSTR, GUID, HSTRING, Interface};

use crate::color::{CamColor, M3};
pub use crate::exif::Meta;
use crate::exif as tiff;

pub const RAW_EXTS: &[&str] = &["srw", "dng", "nef", "cr2", "cr3", "arw", "orf", "rw2", "raf", "pef", "nrw", "3fr", "erf", "mef", "mos", "kdc", "dcr", "iiq", "x3f"];
pub const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "jpe", "png", "tif", "tiff", "heic", "heif", "hif", "webp", "bmp", "jxr", "wdp"];

pub fn ext_of(p: &Path) -> String { p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }
pub fn is_raw(p: &Path) -> bool { RAW_EXTS.contains(&ext_of(p).as_str()) }
pub fn is_photo(p: &Path) -> bool { let e = ext_of(p); RAW_EXTS.contains(&e.as_str()) || IMAGE_EXTS.contains(&e.as_str()) }

pub enum Pixels {
    /// Bayer mosaic as stored by the camera; the GPU crops, demosaics and orients it.
    Cfa {
        data: Vec<u16>,
        w: u32,
        h: u32,
        /// Active area inside the mosaic: x, y, w, h.
        crop: [u32; 4],
        /// Colour (0 R, 1 G, 2 B) of the 2x2 cells (x&1) + (y&1)*2 from the crop origin.
        colors: [u8; 4],
        /// Black level per cell, 0..1 of the 16-bit range.
        black: [f32; 4],
        /// Per cell: white-balance multiplier / (white - black), in 16-bit units.
        mul: [f32; 4],
    },
    /// 8-bit sRGB, BGRA.
    Bgra8 { data: Vec<u8>, w: u32, h: u32 },
    /// 16-bit sRGB, RGBA (16-bit TIFF/PNG keep their precision).
    Rgba16 { data: Vec<u16>, w: u32, h: u32 },
}

impl Pixels {
    /// Size before orientation (after the raw crop).
    pub fn size(&self) -> (u32, u32) {
        match self { Pixels::Cfa { crop, .. } => (crop[2], crop[3]), Pixels::Bgra8 { w, h, .. } | Pixels::Rgba16 { w, h, .. } => (*w, *h) }
    }

    /// 8-bit BGRA (previews, placed images). None for a raw mosaic.
    pub fn into_bgra8(self) -> Option<(Vec<u8>, u32, u32)> {
        match self {
            Pixels::Bgra8 { data, w, h } => Some((data, w, h)),
            Pixels::Rgba16 { data, w, h } => Some((data.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]].map(|v| (v >> 8) as u8)).collect(), w, h)),
            Pixels::Cfa { .. } => None,
        }
    }
}

pub struct Decoded {
    pub px: Pixels,
    /// EXIF orientation 1..8.
    pub orientation: u16,
    pub meta: Meta,
    /// Raw colour science (None for developed files: those are already sRGB).
    pub cam: Option<CamColor>,
    /// How it was decoded, shown when something unusual happened.
    pub note: String,
    pub millis: u32,
}

impl Decoded {
    /// Size after orientation.
    pub fn oriented_size(&self) -> (u32, u32) {
        let (w, h) = self.px.size();
        if self.orientation >= 5 { (h, w) } else { (w, h) }
    }
}

/// Decode a photo at full resolution (or limited to `max_dim` for placed layers).
pub fn decode(path: &Path, max_dim: u32) -> Result<Decoded, String> {
    let t0 = std::time::Instant::now();
    let mut d = if is_raw(path) { decode_raw_any(path)? } else { decode_wic_file(path, max_dim)? };
    d.millis = t0.elapsed().as_millis() as u32;
    Ok(d)
}

fn decode_raw_any(path: &Path) -> Result<Decoded, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("Couldn't open the file: {e}"))?;
    // memory-mapped: the TIFF walker only touches the header pages
    let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| e.to_string())?;
    let info = tiff::parse(&map);
    let raw_err = match decode_rawloader(&map) {
        Ok(mut d) => {
            if let Some(i) = &info { d.meta = i.meta.clone(); }
            return Ok(d);
        }
        Err(e) => e,
    };
    // Windows Raw Image Extension (develops the raw with Microsoft's defaults)
    if let Ok(mut d) = decode_wic_file(path, 16384) {
        d.note = format!("Opened with Windows' Raw Image Extension (built-in raw decoder: {raw_err}).");
        if let Some(i) = &info { d.meta = i.meta.clone(); }
        return Ok(d);
    }
    // last resort: the JPEG preview the camera embedded in the raw file
    if let Some(i) = &info {
        if let Some(&(off, len)) = i.jpegs.iter().max_by_key(|j| j.1) {
            if let Ok(mut d) = decode_wic_memory(&map[off..off + len], 16384) {
                d.note = format!("Showing the camera's embedded JPEG preview: the raw data couldn't be decoded ({raw_err}).");
                d.meta = i.meta.clone();
                if d.orientation == 1 { d.orientation = i.orientation; }
                return Ok(d);
            }
        }
    }
    Err(format!("Couldn't decode this raw file: {raw_err}"))
}

fn decode_rawloader(bytes: &[u8]) -> Result<Decoded, String> {
    let img = rawloader::decode(&mut &bytes[..]).map_err(|e| {
        let e = e.to_string();
        // its own text for this asks people to report a bug
        if e.contains("panic") { "the file is damaged or incomplete".into() } else { e }
    })?;
    if img.cpp != 1 { return Err("not a Bayer sensor".into()); }
    let neutral_wb = img.neutralwb();
    let data = match img.data {
        rawloader::RawImageData::Integer(v) => v,
        rawloader::RawImageData::Float(_) => return Err("floating-point raw data".into()),
    };
    let (w, h) = (img.width as u32, img.height as u32);
    // crops: top, right, bottom, left margins
    let [ct, cr, cb, cl] = img.crops.map(|v| v as u32);
    let cw = w.saturating_sub(cl + cr).max(2) & !1;
    let ch = h.saturating_sub(ct + cb).max(2) & !1;
    let mut colors = [0u8; 4];
    for (i, c) in colors.iter_mut().enumerate() {
        let col = img.cfa.color_at(ct as usize + i / 2, cl as usize + i % 2);
        *c = if col == 3 { 1 } else { col.min(2) as u8 };
    }
    if !colors.contains(&0) || !colors.contains(&2) { return Err(format!("unsupported colour filter \"{}\"", img.cfa.name)); }
    // as-shot white balance (G = 1); fall back to daylight from the colour matrix
    let mut wb = img.wb_coeffs;
    if !(wb[0] > 0.0 && wb[1] > 0.0 && wb[2] > 0.0) || wb.iter().take(3).any(|v| !v.is_finite()) { wb = neutral_wb; }
    let as_shot = [wb[0] as f64 / wb[1] as f64, 1.0, wb[2] as f64 / wb[1] as f64];
    let mut black = [0f32; 4];
    let mut mul = [0f32; 4];
    for i in 0..4 {
        let c = colors[i] as usize;
        let (b, wl) = (img.blacklevels[c] as f32, img.whitelevels[c] as f32);
        black[i] = b / 65535.0;
        mul[i] = as_shot[c] as f32 * 65535.0 / (wl - b).max(1.0);
    }
    let x = img.xyz_to_cam;
    let cam_xyz: M3 = [0, 1, 2].map(|r| [0, 1, 2].map(|c| x[r][c] as f64));
    let known = cam_xyz.iter().flatten().any(|v| v.abs() > 1e-6);
    let cam = if known { CamColor::new(cam_xyz, as_shot) } else {
        // unknown camera matrix: treat camera RGB as sRGB primaries
        let inv = crate::color::m3_inv(&crate::color::XYZ_RGB);
        CamColor::new(inv, as_shot)
    };
    Ok(Decoded {
        px: Pixels::Cfa { data, w, h, crop: [cl, ct, cw, ch], colors, black, mul },
        orientation: img.orientation.to_u16().clamp(1, 8),
        meta: Meta { make: img.clean_make.clone(), model: img.clean_model.clone(), ..Default::default() },
        cam: Some(cam),
        note: String::new(),
        millis: 0,
    })
}

// ---------------------------------------------------------------------------------------------- WIC

fn factory() -> Result<IWICImagingFactory, String> {
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.map_err(|e| format!("WIC: {e}"))
}

fn decode_wic_file(path: &Path, max_dim: u32) -> Result<Decoded, String> {
    let f = factory()?;
    let dec = unsafe { f.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand) }
        .map_err(|e| wic_error(e, path))?;
    decode_wic(&f, &dec, max_dim)
}

pub fn decode_wic_memory(bytes: &[u8], max_dim: u32) -> Result<Decoded, String> {
    let f = factory()?;
    unsafe {
        let s = f.CreateStream().map_err(|e| e.to_string())?;
        s.InitializeFromMemory(bytes).map_err(|e| e.to_string())?;
        let dec = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(|e| e.to_string())?;
        decode_wic(&f, &dec, max_dim)
    }
}

fn wic_error(e: windows::core::Error, path: &Path) -> String {
    let ext = ext_of(path);
    if e.code().0 as u32 == 0x88982F50 {
        // WINCODEC_ERR_COMPONENTNOTFOUND: no codec installed for this format
        if ext == "heic" || ext == "heif" || ext == "hif" { return "HEIC needs the free \"HEIF Image Extensions\" from the Microsoft Store.".into(); }
        if is_raw(path) { return "This raw format needs the \"Raw Image Extension\" from the Microsoft Store.".into(); }
        return format!("Windows has no decoder for .{ext} files.");
    }
    format!("Couldn't read the image: {e}")
}

fn decode_wic(f: &IWICImagingFactory, dec: &IWICBitmapDecoder, max_dim: u32) -> Result<Decoded, String> {
    unsafe {
        let frame = dec.GetFrame(0).map_err(|e| e.to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(|e| e.to_string())?;
        if w == 0 || h == 0 { return Err("empty image".into()); }
        let mut meta = Meta::default();
        let mut orientation = 1u16;
        if let Ok(q) = frame.GetMetadataQueryReader() {
            let get = |name: &str| -> Option<PROPVARIANT> {
                let mut pv = PROPVARIANT::default();
                q.GetMetadataByName(&HSTRING::from(name), &mut pv).ok().map(|_| pv)
            };
            orientation = ["System.Photo.Orientation", "/app1/ifd/{ushort=274}", "/ifd/{ushort=274}"].iter()
                .find_map(|n| get(n).and_then(|pv| u16::try_from(&pv).ok())).unwrap_or(1).clamp(1, 8);
            let s = |n: &str| get(n).and_then(|pv| BSTR::try_from(&pv).ok()).map(|b| String::from_utf16_lossy(&b)).unwrap_or_default();
            let d = |n: &str| get(n).and_then(|pv| f64::try_from(&pv).ok()).unwrap_or(0.0) as f32;
            meta.make = s("System.Photo.CameraManufacturer");
            meta.model = s("System.Photo.CameraModel");
            meta.lens = s("System.Photo.LensModel");
            meta.focal = d("System.Photo.FocalLength");
            meta.fnumber = d("System.Photo.FNumber");
            meta.exposure = d("System.Photo.ExposureTime");
            meta.iso = get("System.Photo.ISOSpeed").and_then(|pv| u32::try_from(&pv).ok().or_else(|| u16::try_from(&pv).ok().map(|v| v as u32))).unwrap_or(0);
        }
        // keep 16-bit sources at 16 bits, everything else at 8
        let pf = frame.GetPixelFormat().map_err(|e| e.to_string())?;
        let deep = [GUID_WICPixelFormat48bppRGB, GUID_WICPixelFormat48bppBGR, GUID_WICPixelFormat64bppRGBA, GUID_WICPixelFormat64bppBGRA,
            GUID_WICPixelFormat64bppPRGBA, GUID_WICPixelFormat64bppPBGRA, GUID_WICPixelFormat16bppGray, GUID_WICPixelFormat64bppRGB,
            GUID_WICPixelFormat48bppRGBHalf, GUID_WICPixelFormat64bppRGBAHalf, GUID_WICPixelFormat64bppRGBHalf, GUID_WICPixelFormat128bppRGBAFloat,
            GUID_WICPixelFormat128bppRGBFloat, GUID_WICPixelFormat96bppRGBFloat].contains(&pf);
        let limit = max_dim.min(16384);
        let s = (limit as f32 / w.max(h) as f32).min(1.0);
        let (tw, th) = (((w as f32 * s) as u32).max(1), ((h as f32 * s) as u32).max(1));
        let src: IWICBitmapSource = if (tw, th) != (w, h) {
            let sc = f.CreateBitmapScaler().map_err(|e| e.to_string())?;
            sc.Initialize(&frame, tw, th, WICBitmapInterpolationModeHighQualityCubic).map_err(|e| e.to_string())?;
            sc.cast().map_err(|e| e.to_string())?
        } else { frame.cast().map_err(|e| e.to_string())? };
        let conv = f.CreateFormatConverter().map_err(|e| e.to_string())?;
        let target: GUID = if deep { GUID_WICPixelFormat64bppRGBA } else { GUID_WICPixelFormat32bppBGRA };
        conv.Initialize(&src, &target, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(|e| e.to_string())?;
        let px = if deep {
            let mut data = vec![0u16; (tw * th * 4) as usize];
            let bytes = std::slice::from_raw_parts_mut(data.as_mut_ptr() as *mut u8, data.len() * 2);
            conv.CopyPixels(std::ptr::null(), tw * 8, bytes).map_err(|e| e.to_string())?;
            Pixels::Rgba16 { data, w: tw, h: th }
        } else {
            let mut data = vec![0u8; (tw * th * 4) as usize];
            conv.CopyPixels(std::ptr::null(), tw * 4, &mut data).map_err(|e| e.to_string())?;
            Pixels::Bgra8 { data, w: tw, h: th }
        };
        Ok(Decoded { px, orientation, meta, cam: None, note: String::new(), millis: 0 })
    }
}

/// Small preview for the filmstrip: embedded JPEG for raws (fast), WIC scaler otherwise.
/// Returns RGBA, already upright.
pub fn thumbnail(path: &Path, max: u32) -> Option<(Vec<u8>, u32, u32)> {
    let d = if is_raw(path) {
        let file = std::fs::File::open(path).ok()?;
        let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
        let info = tiff::parse(&map)?;
        // the smallest preview that is still big enough, else the biggest
        let mut js: Vec<_> = info.jpegs.clone();
        js.sort_by_key(|j| j.1);
        let mut out = None;
        for &(off, len) in &js {
            if let Ok(mut d) = decode_wic_memory(&map[off..off + len], max) {
                if d.orientation == 1 { d.orientation = info.orientation; }
                let big = { let (w, h) = d.px.size(); w.max(h) >= max };
                out = Some(d);
                if big { break; }
            }
        }
        out?
    } else {
        decode_wic_file(path, max).ok()?
    };
    let (data, w, h) = d.px.into_bgra8()?;
    Some(orient_rgba(&data, w, h, d.orientation))
}

/// BGRA -> upright opaque RGBA (EXIF orientation applied).
pub fn orient_rgba(bgra: &[u8], w: u32, h: u32, o: u16) -> (Vec<u8>, u32, u32) { orient(bgra, w, h, o, false) }
/// BGRA -> upright RGBA keeping transparency (placed images).
pub fn orient_rgba_keep_alpha(bgra: &[u8], w: u32, h: u32, o: u16) -> (Vec<u8>, u32, u32) { orient(bgra, w, h, o, true) }

fn orient(bgra: &[u8], w: u32, h: u32, o: u16, alpha: bool) -> (Vec<u8>, u32, u32) {
    let (ow, oh) = if o >= 5 { (h, w) } else { (w, h) };
    let mut out = vec![0u8; (ow * oh * 4) as usize];
    let m = orientation_map(o, w, h);
    for y in 0..oh {
        for x in 0..ow {
            let sx = (m[0][0] * x as i64 + m[0][1] * y as i64 + m[0][2]) as u32;
            let sy = (m[1][0] * x as i64 + m[1][1] * y as i64 + m[1][2]) as u32;
            let s = ((sy * w + sx) * 4) as usize;
            let d = ((y * ow + x) * 4) as usize;
            out[d] = bgra[s + 2];
            out[d + 1] = bgra[s + 1];
            out[d + 2] = bgra[s];
            out[d + 3] = if alpha { bgra[s + 3] } else { 255 };
        }
    }
    (out, ow, oh)
}

/// Integer map from upright pixel (x, y) to stored pixel for EXIF orientation `o` of a
/// stored image w x h: rows are [ax, ay, c] for x and y.
pub fn orientation_map(o: u16, w: u32, h: u32) -> [[i64; 3]; 2] {
    let (w1, h1) = (w as i64 - 1, h as i64 - 1);
    match o {
        2 => [[-1, 0, w1], [0, 1, 0]],
        3 => [[-1, 0, w1], [0, -1, h1]],
        4 => [[1, 0, 0], [0, -1, h1]],
        5 => [[0, 1, 0], [1, 0, 0]],
        6 => [[0, 1, 0], [-1, 0, h1]],
        7 => [[0, -1, w1], [-1, 0, h1]],
        8 => [[0, -1, w1], [1, 0, 0]],
        _ => [[1, 0, 0], [0, 1, 0]],
    }
}
