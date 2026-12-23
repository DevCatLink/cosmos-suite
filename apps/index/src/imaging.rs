//! Image loading with Windows.Graphics.Imaging (every codec Windows has: JPEG, HEIC, PNG, WebP…,
//! EXIF orientation applied, scaled inside the decoder so a 12 MP photo never fully decodes).
//!
//! For CLIP we normally read Cosmos Gallery's cached thumbnail (upright JPEG, 384 px short side):
//! decoding that costs ~3 ms instead of ~150 ms for the original, and it exists for videos too.

use std::path::Path;

use windows::Graphics::Imaging::*;
use windows::Storage::Streams::IRandomAccessStream;
use windows::Storage::{FileAccessMode, StorageFile};
use windows::core::HSTRING;

/// CLIP input side.
pub const SIDE: u32 = 224;
const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
const STD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];

fn err(e: windows::core::Error) -> String { e.message().to_string() }

pub fn open_stream(path: &Path) -> Result<IRandomAccessStream, String> {
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str())).map_err(err)?.join().map_err(err)?;
    f.OpenAsync(FileAccessMode::Read).map_err(err)?.join().map_err(err)
}

pub fn decoder(stream: &IRandomAccessStream) -> Result<BitmapDecoder, String> {
    BitmapDecoder::CreateAsync(stream).map_err(err)?.join().map_err(err)
}

/// The size to ask the decoder for so that the upright picture gets `w` × `h`. For photos stored
/// sideways (EXIF) that depends on whether Windows scales before or after turning them; it isn't
/// documented, so it is found out once with the first such photo.
fn scaled_size(d: &BitmapDecoder, w: u32, h: u32) -> (u32, u32) {
    static BEFORE_TURNING: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !turned(d) { return (w, h); }
    let probe = || -> windows::core::Result<bool> {
        let t = BitmapTransform::new()?;
        t.SetScaledWidth(16)?;
        t.SetScaledHeight(32)?;
        let b = d.GetSoftwareBitmapTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, &t,
            ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage)?.join()?;
        Ok(b.PixelWidth()? == 32)
    };
    if *BEFORE_TURNING.get_or_init(|| probe().unwrap_or(false)) { (h, w) } else { (w, h) }
}

/// Stored sideways: width and height change places when it is shown upright.
fn turned(d: &BitmapDecoder) -> bool {
    d.PixelWidth().ok() != d.OrientedPixelWidth().ok()
}

/// The middle 224×224 of an RGBA8 picture.
fn crop(px: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (x, y, s) = ((w - SIDE) as usize / 2, (h - SIDE) as usize / 2, SIDE as usize);
    (y..y + s).flat_map(|r| &px[(r * w as usize + x) * 4..][..s * 4]).copied().collect()
}

/// Decode `path` scaled so its short side is 224 px and center-cropped to 224×224, as RGBA8.
pub fn load_square_rgba(path: &Path) -> Result<Vec<u8>, String> {
    let d = decoder(&open_stream(path)?)?;
    let (w, h) = (d.OrientedPixelWidth().map_err(err)?, d.OrientedPixelHeight().map_err(err)?);
    if w == 0 || h == 0 { return Err("empty image".into()); }
    let s = SIDE as f64 / w.min(h) as f64;
    let (sw, sh) = (((w as f64 * s).round() as u32).max(SIDE), ((h as f64 * s).round() as u32).max(SIDE));
    let t = BitmapTransform::new().map_err(err)?;
    let (tw, th) = scaled_size(&d, sw, sh);
    t.SetScaledWidth(tw).map_err(err)?;
    t.SetScaledHeight(th).map_err(err)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).map_err(err)?;
    let turned = turned(&d);
    if !turned { t.SetBounds(BitmapBounds { X: (sw - SIDE) / 2, Y: (sh - SIDE) / 2, Width: SIDE, Height: SIDE }).map_err(err)?; }
    let px = d.GetPixelDataTransformedAsync(BitmapPixelFormat::Rgba8, BitmapAlphaMode::Ignore, &t,
            ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)
        .map_err(err)?.join().map_err(err)?.DetachPixelData().map_err(err)?;
    if turned && px.len() == (sw * sh * 4) as usize { return Ok(crop(&px, sw, sh)); }
    if px.len() != (SIDE * SIDE * 4) as usize { return Err(format!("decoder returned {} bytes", px.len())); }
    Ok(px.to_vec())
}

/// RGBA8 224×224 → CLIP-normalized planar RGB (CHW), appended to `out`.
pub fn to_chw(rgba: &[u8], out: &mut Vec<f32>) {
    let n = (SIDE * SIDE) as usize;
    let base = out.len();
    out.resize(base + 3 * n, 0.0);
    for i in 0..n {
        for c in 0..3 {
            out[base + c * n + i] = (rgba[i * 4 + c] as f32 / 255.0 - MEAN[c]) / STD[c];
        }
    }
}

/// CHW → HWC (SNPE DLCs converted from ONNX usually take NHWC).
pub fn chw_to_hwc(chw: &[f32]) -> Vec<f32> {
    let n = (SIDE * SIDE) as usize;
    let mut o = vec![0.0; chw.len()];
    for b in 0..chw.len() / (3 * n) {
        for i in 0..n { for c in 0..3 { o[b * 3 * n + i * 3 + c] = chw[b * 3 * n + c * n + i]; } }
    }
    o
}

/// Decode for text recognition: Gray8, longest side ≤ `max_side`, EXIF orientation applied.
pub fn load_for_ocr(path: &Path, max_side: u32) -> Result<SoftwareBitmap, String> {
    let d = decoder(&open_stream(path)?)?;
    bitmap_for_ocr(&d, max_side)
}

pub fn bitmap_for_ocr(d: &BitmapDecoder, max_side: u32) -> Result<SoftwareBitmap, String> {
    let (w, h) = (d.OrientedPixelWidth().map_err(err)?, d.OrientedPixelHeight().map_err(err)?);
    let s = (max_side as f64 / w.max(h) as f64).min(1.0);
    let t = BitmapTransform::new().map_err(err)?;
    let (tw, th) = scaled_size(d, ((w as f64 * s) as u32).max(1), ((h as f64 * s) as u32).max(1));
    t.SetScaledWidth(tw).map_err(err)?;
    t.SetScaledHeight(th).map_err(err)?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant).map_err(err)?;
    d.GetSoftwareBitmapTransformedAsync(BitmapPixelFormat::Gray8, BitmapAlphaMode::Ignore, &t,
            ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage)
        .map_err(err)?.join().map_err(err)
}

/// Fixed sample images for `--bench` (bundled: generated, no files): flat colours, stripes, a
/// disc. They make every backend do identical work and give a sanity check for the text encoder
/// ("a red circle" must match the red disc best).
pub fn sample_images() -> Vec<(&'static str, Vec<u8>)> {
    let s = SIDE as usize;
    let mut out = Vec::new();
    let mut img = |name: &'static str, f: &dyn Fn(usize, usize) -> [u8; 3]| {
        let mut v = vec![255u8; s * s * 4];
        for y in 0..s { for x in 0..s { let c = f(x, y); v[(y * s + x) * 4..][..3].copy_from_slice(&c); } }
        out.push((name, v));
    };
    img("a red circle on a white background", &|x, y| {
        let (dx, dy) = (x as f32 - 112.0, y as f32 - 112.0);
        if dx * dx + dy * dy < 70.0 * 70.0 { [220, 20, 30] } else { [250, 250, 250] }
    });
    img("blue and white stripes", &|_, y| if (y / 16) % 2 == 0 { [20, 60, 220] } else { [250, 250, 250] });
    img("a green field under a blue sky", &|_, y| if y < 100 { [110, 170, 240] } else { [60, 150, 40] });
    img("a black and white checkerboard", &|x, y| if ((x / 28) + (y / 28)) % 2 == 0 { [10, 10, 10] } else { [245, 245, 245] });
    img("a yellow square on a black background", &|x, y| if (56..168).contains(&x) && (56..168).contains(&y) { [240, 210, 20] } else { [5, 5, 5] });
    img("an orange sunset gradient", &|_, y| { let t = y as f32 / 224.0; [(250.0 - 40.0 * t) as u8, (160.0 - 120.0 * t) as u8, (60.0 + 40.0 * t) as u8] });
    img("a purple background", &|_, _| [120, 40, 160]);
    img("a grey noise texture", &|x, y| { let v = ((x * 7919 + y * 104_729) % 97) as u8 * 2 + 30; [v, v, v] });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_takes_the_middle() {
        let (w, h) = (300u32, 226u32);
        let px: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x % 256) as u8, y as u8, 0, 255])).collect();
        let c = crop(&px, w, h);
        assert_eq!(c.len(), (SIDE * SIDE * 4) as usize);
        assert_eq!((c[0], c[1]), (38, 1));
        assert_eq!((c[c.len() - 4], c[c.len() - 3]), ((38 + 223 - 256) as u8, 224));
    }
}
