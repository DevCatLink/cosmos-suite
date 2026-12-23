//! Export: renders the developed photo at full (or reduced) size in horizontal bands and streams
//! each band straight into a WIC encoder (JPEG, PNG or 16-bit TIFF). Only one band lives in
//! memory, so a 20 MP 16-bit TIFF needs ~20 MB of RAM, and the UI keeps running between bands.

use std::path::{Path, PathBuf};

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{IPropertyBag2, PROPBAG2};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, HSTRING, PWSTR};

use super::{Engine, Pass, Source, Targets};
use crate::color::Aff;
use crate::doc::Doc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Format { Jpeg, Png, Tiff16 }

impl Format {
    pub const ALL: [Format; 3] = [Format::Jpeg, Format::Png, Format::Tiff16];
    pub fn name(self) -> &'static str { match self { Format::Jpeg => "JPEG", Format::Png => "PNG", Format::Tiff16 => "TIFF 16-bit" } }
    pub fn ext(self) -> &'static str { match self { Format::Jpeg => "jpg", Format::Png => "png", Format::Tiff16 => "tif" } }
}

/// Size presets: long edge in pixels (0 = full size).
pub const SIZES: &[(&str, u32)] = &[("Full size", 0), ("4K · 3840 px", 3840), ("2560 px", 2560), ("Full HD · 1920 px", 1920), ("Web · 1600 px", 1600), ("Instagram · 1080 px", 1080)];

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub format: Format,
    /// JPEG quality 0..1.
    pub quality: f32,
    /// Index into SIZES.
    pub size: usize,
    /// Empty = next to the photo.
    pub folder: String,
    /// Appended to the file name, e.g. "-edit".
    pub suffix: String,
}

impl Default for Settings {
    fn default() -> Self { Settings { format: Format::Jpeg, quality: 0.92, size: 0, folder: String::new(), suffix: "-edit".into() } }
}

impl Settings {
    pub fn out_path(&self, photo: &Path) -> PathBuf {
        let dir = if self.folder.trim().is_empty() { photo.parent().map(Path::to_path_buf).unwrap_or_default() } else { PathBuf::from(&self.folder) };
        let stem = photo.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "photo".into());
        let mut p = dir.join(format!("{stem}{}.{}", self.suffix, self.format.ext()));
        // never overwrite the original or an earlier export
        let mut n = 2;
        while p.exists() || p == photo { p = dir.join(format!("{stem}{}-{n}.{}", self.suffix, self.format.ext())); n += 1; }
        p
    }
    pub fn scaled(&self, w: u32, h: u32) -> (u32, u32) {
        let long = SIZES.get(self.size).map(|s| s.1).unwrap_or(0);
        if long == 0 || w.max(h) <= long { return (w, h); }
        let s = long as f64 / w.max(h) as f64;
        (((w as f64 * s).round() as u32).max(1), ((h as f64 * s).round() as u32).max(1))
    }
}

pub struct Job {
    pub path: PathBuf,
    tmp: PathBuf,
    pub w: u32,
    pub h: u32,
    y: u32,
    band: u32,
    format: Format,
    doc: Doc,
    /// The photo's GPU source when it isn't the one on screen (batch export).
    own_source: Option<Source>,
    tg: Targets,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    rows: Vec<u8>,
    enc: Option<(IWICBitmapEncoder, IWICBitmapFrameEncode, IWICStream)>,
    /// The original photo (its date, camera and lens go into the export).
    photo: PathBuf,
    /// The photo has camera data but it couldn't be written; the picture itself is fine.
    pub no_camera_data: bool,
}

impl Job {
    /// `source`: Some for a photo that isn't the one being shown.
    pub fn begin(engine: &Engine, doc: &Doc, source: Option<Source>, settings: &Settings, photo: &Path) -> Result<Job, String> {
        let src = source.as_ref().or(engine.source.as_ref()).ok_or("no photo")?;
        let (ow, oh) = crate::geom::out_size(&doc.develop.geom, src.w as f64, src.h as f64);
        let (w, h) = settings.scaled(ow, oh);
        if w > 16384 { return Err("The photo is too wide to export (16384 px max).".into()); }
        let path = settings.out_path(photo);
        if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|e| format!("Couldn't create {}: {e}", d.display()))?; }
        let tmp = path.with_extension(format!("{}.part", settings.format.ext()));
        let enc = encoder(&tmp, settings.format, settings.quality, w, h).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("Couldn't start the {} encoder: {e}", settings.format.name())
        })?;
        // bands of ~32 MB of half floats
        let band = ((32u64 << 20) / (w as u64 * 8)).clamp(32, 2048) as u32;
        Ok(Job { path, tmp, w, h, y: 0, band, format: settings.format, doc: doc.clone(), own_source: source, tg: Targets::default(), staging: None, rows: Vec::new(), enc: Some(enc), photo: photo.to_path_buf(), no_camera_data: false })
    }

    pub fn progress(&self) -> f32 { self.y as f32 / self.h.max(1) as f32 }

    /// Render and encode the next band. Ok(true) while there's more to do.
    pub fn step(&mut self, engine: &mut Engine) -> Result<bool, String> {
        // a batch photo is swapped in just for this band; the photo on screen stays loaded
        let swapped = self.own_source.is_some();
        if swapped { std::mem::swap(&mut engine.source, &mut self.own_source); }
        let r = self.step_inner(engine);
        if swapped { std::mem::swap(&mut engine.source, &mut self.own_source); }
        r
    }

    fn step_inner(&mut self, engine: &mut Engine) -> Result<bool, String> {
        let src = engine.source.as_ref().ok_or("no photo")?;
        let (sw, sh) = (src.w as f64, src.h as f64);
        let meta = src.meta.clone();
        let (ow, oh) = crate::geom::out_size(&self.doc.develop.geom, sw, sh);
        let bh = self.band.min(self.h - self.y);
        let s = self.w as f64 / ow as f64;
        let o_from_t = Aff::scale(1.0 / s, 1.0 / s).then_after(&Aff::translate(0.0, self.y as f64));
        let pass = Pass { w: self.w, h: bh, s_from_t: crate::geom::source_from_out(&self.doc.develop.geom, sw, sh).then_after(&o_from_t), o_from_t, out: (ow as f64, oh as f64) };
        let comp = engine.render(&self.doc, &pass, &mut self.tg, None).ok_or("not enough graphics memory for the export")?;
        let deep = self.format == Format::Tiff16;
        let fmt = if deep { DXGI_FORMAT_R16G16B16A16_UNORM } else { DXGI_FORMAT_R8G8B8A8_UNORM };
        if !engine.output(&mut self.tg, comp, fmt, None, false, !deep) { return Err("output pass failed".into()); }
        if !engine.staging_copy(&self.tg.out, &mut self.staging) { return Err("couldn't read back the image".into()); }
        let Some((st, ..)) = &self.staging else { return Err("staging".into()) };
        let w = self.w as usize;
        let bpp = if deep { 6 } else { 3 };
        self.rows.resize(w * bh as usize * bpp, 0);
        let rows = &mut self.rows;
        let ok = engine.read_staging(st, true, &mut |p, pitch| unsafe {
            for y in 0..bh as usize {
                let line = p.add(y * pitch);
                let out = &mut rows[y * w * bpp..(y + 1) * w * bpp];
                if deep {
                    // RGBA16 -> RGB16 (48bppRGB)
                    let src = std::slice::from_raw_parts(line as *const u16, w * 4);
                    let dst = std::slice::from_raw_parts_mut(out.as_mut_ptr() as *mut u16, w * 3);
                    for x in 0..w { dst[x * 3] = src[x * 4]; dst[x * 3 + 1] = src[x * 4 + 1]; dst[x * 3 + 2] = src[x * 4 + 2]; }
                } else {
                    // RGBA8 -> BGR8 (24bppBGR)
                    let src = std::slice::from_raw_parts(line, w * 4);
                    for x in 0..w { out[x * 3] = src[x * 4 + 2]; out[x * 3 + 1] = src[x * 4 + 1]; out[x * 3 + 2] = src[x * 4]; }
                }
            }
        });
        if !ok { return Err("couldn't map the image".into()); }
        let (_, frame, _) = self.enc.as_ref().ok_or("encoder closed")?;
        unsafe { frame.WritePixels(bh, (w * bpp) as u32, &self.rows) }.map_err(|e| format!("encoder: {e}"))?;
        self.y += bh;
        if self.y < self.h { return Ok(true); }
        // finish: commit, close the file, rename into place
        if let Some((e, f, s)) = &self.enc {
            // on an error (disk full) `enc` stays set, so dropping the job deletes the partial file
            unsafe {
                f.Commit().map_err(|e| format!("encoder: {e}"))?;
                e.Commit().map_err(|e| format!("encoder: {e}"))?;
                let _ = s.Commit(STGC_DEFAULT);
            }
        }
        self.enc = None;
        let cam = crate::metadata::Camera::of_photo(&self.photo, &meta);
        self.no_camera_data = !cam.is_empty() && crate::metadata::write(&self.tmp, &cam, self.w, self.h).is_err();
        if let Err(e) = std::fs::rename(&self.tmp, &self.path) {
            let _ = std::fs::remove_file(&self.tmp);
            return Err(format!("Couldn't write {}: {e}", self.path.display()));
        }
        self.tg.release();
        Ok(false)
    }
}

impl Job {
    /// Placed images that are missing from the export.
    pub fn missing_images(&self, engine: &Engine) -> Vec<String> { engine.missing_images(&self.doc) }
}

impl Drop for Job {
    fn drop(&mut self) {
        // a cancelled or failed export leaves no half-written file behind
        if self.enc.take().is_some() { let _ = std::fs::remove_file(&self.tmp); }
    }
}

fn encoder(path: &Path, format: Format, quality: f32, w: u32, h: u32) -> windows::core::Result<(IWICBitmapEncoder, IWICBitmapFrameEncode, IWICStream)> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = f.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let container = match format { Format::Jpeg => GUID_ContainerFormatJpeg, Format::Png => GUID_ContainerFormatPng, Format::Tiff16 => GUID_ContainerFormatTiff };
        let enc = f.CreateEncoder(&container, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut bag: Option<IPropertyBag2> = None;
        enc.CreateNewFrame(&mut frame, &mut bag)?;
        let frame = frame.unwrap();
        if let Some(bag) = &bag {
            if format == Format::Jpeg {
                let mut name: Vec<u16> = "ImageQuality\0".encode_utf16().collect();
                let opt = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
                let _ = bag.Write(1, &opt, &VARIANT::from(quality.clamp(0.0, 1.0)));
            }
        }
        frame.Initialize(bag.as_ref())?;
        frame.SetSize(w, h)?;
        let _ = frame.SetResolution(300.0, 300.0);
        let want: GUID = if format == Format::Tiff16 { GUID_WICPixelFormat48bppRGB } else { GUID_WICPixelFormat24bppBGR };
        let mut pf = want;
        frame.SetPixelFormat(&mut pf)?;
        if pf != want { return Err(windows::core::Error::new(windows::core::HRESULT(0x88982F80u32 as i32), "pixel format not supported")); }
        Ok((enc, frame, stream))
    }
}
