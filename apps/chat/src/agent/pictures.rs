//! Pictures in a chat: from the user (dropped, pasted, picked), from a file the model looks at, and drawn ones. Each is
//! kept as a smaller JPEG in a folder of its chat, so that the chat still has it when the file is gone. Windows' own
//! codecs read them. The page and the saved chat only get a small preview.
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use windows::Win32::Graphics::Imaging::*;
use windows::core::{GUID, HSTRING};

use super::prompt::raw_file;

#[allow(dead_code)] // shared with the file picker and Cosmos Gallery
#[path = "../../../common/picker/src/wic.rs"]
mod wic;
use wic::Bitmap;

/// The longest side of what is kept. The models see less than that.
const KEPT: u32 = 1600;
/// The longest side of what the engine gets: more than any of the models takes in.
const RAW: u32 = 1280;
const PREVIEW: u32 = 320;
const LARGE_PREVIEW: u32 = 720;
pub const MAX_BYTES: u64 = 60 << 20;
/// As many with one message.
pub const MAX: usize = 6;

const NOT_READ: &str = "This kind of picture can’t be read.";

pub fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "heif", "avif", "tif", "tiff", "jxl", "ico", "dng", "arw", "srw", "cr2", "cr3", "nef", "jfif"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

fn all() -> PathBuf { crate::util::data_dir().join("pictures") }
/// `chat`: its id, which another PC can have sent.
fn folder(chat: &str) -> Option<PathBuf> { (chat.len() == 32 && chat.bytes().all(|b| b.is_ascii_hexdigit())).then(|| all().join(chat)) }

/// The pictures of a chat that is gone.
pub fn forget(chat: &str) { if let Some(d) = folder(chat) { let _ = std::fs::remove_dir_all(d); } }

/// The chats that have pictures here.
pub fn chats() -> Vec<String> { std::fs::read_dir(all()).into_iter().flatten().flatten().map(|d| d.file_name().to_string_lossy().into_owned()).collect() }

/// Takes away what only the engine needed.
pub fn tidy() {
    for d in std::fs::read_dir(all()).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|e| e == "ppm" || e == "part") { let _ = std::fs::remove_file(f.path()); }
        }
    }
}

/// White behind what is see-through.
fn on_white(mut b: Bitmap) -> Bitmap {
    for p in b.px.chunks_exact_mut(4) { let add = 255 - p[3]; for c in &mut p[..3] { *c = c.saturating_add(add); } p[3] = 255; }
    b
}

fn decode(d: IWICBitmapDecoder, long: u32) -> Result<Bitmap, String> {
    let f = unsafe { d.GetFrame(0) }.map_err(|_| NOT_READ)?;
    wic::decode(&f, long, long, wic::orientation(&f)).map(on_white).map_err(|_| NOT_READ.into())
}
fn decode_file(p: &Path, long: u32) -> Result<Bitmap, String> { decode(wic::open_file(p).map_err(|_| NOT_READ)?, long) }

/// Writes a finished picture. PNG for what the user gets, JPEG for what is kept.
fn save(to: &Path, kind: &GUID, b: &Bitmap) -> windows::core::Result<()> {
    unsafe {
        let f = wic::factory()?;
        let s = f.CreateStream()?;
        s.InitializeFromFilename(&HSTRING::from(to.as_os_str()), windows::Win32::Foundation::GENERIC_WRITE.0)?;
        let e = f.CreateEncoder(kind, std::ptr::null())?;
        e.Initialize(&s, WICBitmapEncoderNoCache)?;
        let (mut frame, mut props) = (None, None);
        e.CreateNewFrame(&mut frame, &mut props)?;
        let frame = frame.ok_or_else(|| windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL))?;
        frame.Initialize(props.as_ref())?;
        frame.SetSize(b.w, b.h)?;
        let mut format = GUID_WICPixelFormat24bppBGR;
        frame.SetPixelFormat(&mut format)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&f.CreateBitmapFromMemory(b.w, b.h, &GUID_WICPixelFormat32bppBGR, b.w * 4, &b.px)?, &format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        frame.WriteSource(&c, std::ptr::null())?;
        frame.Commit()?;
        e.Commit()
    }
}

pub fn base64(b: &[u8]) -> String {
    const L: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 { s.push(if i <= c.len() { L[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }); }
    }
    s
}
/// The bytes in `data:…;base64,…` or in the part after the comma.
pub fn from_base64(s: &str) -> Option<Vec<u8>> {
    let s = s.split_once(',').map_or(s, |x| x.1).trim_end_matches('=');
    let mut out = Vec::with_capacity(s.len() / 4 * 3 + 2);
    let (mut n, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None };
        n = n << 6 | v as u32;
        bits += 6;
        if bits >= 8 { bits -= 8; out.push((n >> bits) as u8); n &= (1 << bits) - 1; }
    }
    Some(out)
}

fn preview(kept: &Path, long: u32) -> Result<String, String> {
    let small = kept.with_extension("part");
    save(&small, &GUID_ContainerFormatJpeg, &decode_file(kept, long)?).map_err(|_| "The picture couldn’t be saved.")?;
    let b = std::fs::read(&small).map_err(|_| "The picture couldn’t be saved.")?;
    let _ = std::fs::remove_file(small);
    Ok(format!("data:image/jpeg;base64,{}", base64(&b)))
}

/// Keeps a picture in the folder of the chat. Gives the file, and how the page shows it: `{path, thumb}`.
fn keep(chat: &str, b: &Bitmap, open: Option<&Path>, large: bool) -> Result<(PathBuf, Value), String> {
    let d = folder(chat).ok_or("This chat has no folder.")?;
    std::fs::create_dir_all(&d).map_err(|e| format!("The picture couldn’t be saved: {e}"))?;
    let to = (1..).map(|i| d.join(format!("{i}.jpg"))).find(|p| !p.exists()).unwrap_or_default();
    save(&to, &GUID_ContainerFormatJpeg, b).map_err(|_| "The picture couldn’t be saved. Is the disk full?")?;
    let thumb = preview(&to, if large { LARGE_PREVIEW } else { PREVIEW })?;
    let v = json!({ "path": open.unwrap_or(&to).to_string_lossy(), "thumb": thumb, "large": large });
    Ok((to, v))
}

pub fn keep_bytes(chat: &str, b: &[u8]) -> Result<(PathBuf, Value), String> {
    keep(chat, &decode(wic::open_memory(b).map_err(|_| NOT_READ)?, KEPT)?, None, false)
}
pub fn keep_file(chat: &str, p: &Path) -> Result<(PathBuf, Value), String> {
    let m = std::fs::metadata(p).map_err(|_| format!("{} can’t be opened.", p.display()))?;
    if m.len() > MAX_BYTES { return Err("This picture is too large.".into()); }
    keep(chat, &decode_file(p, KEPT)?, Some(p), false)
}

/// The engine reads the simplest format there is. False: the picture is gone.
pub fn ready(kept: &Path) -> bool {
    let to = raw_file(kept);
    if to.is_file() { return true; }
    let Ok(b) = decode_file(kept, RAW) else { return false };
    let mut v = format!("P6\n{} {}\n255\n", b.w, b.h).into_bytes();
    v.extend(b.px.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]));
    let part = kept.with_extension("part");
    std::fs::write(&part, v).and_then(|_| std::fs::rename(&part, &to)).is_ok()
}

/// What the drawing engine wrote becomes a PNG for the user. Gives how the page shows it.
pub fn finished(chat: &str, raw: &Path, png: &Path) -> Result<Value, String> {
    let v = std::fs::read(raw).map_err(|_| "The picture didn’t arrive.")?;
    let b = from_ppm(&v).ok_or("The picture didn’t arrive.")?;
    if let Some(d) = png.parent() { std::fs::create_dir_all(d).map_err(|e| format!("The folder can’t be created: {e}"))?; }
    save(png, &GUID_ContainerFormatPng, &b).map_err(|_| "The picture couldn’t be saved. Is the disk full?")?;
    keep(chat, &b, Some(png), true).map(|x| x.1)
}
fn from_ppm(v: &[u8]) -> Option<Bitmap> {
    let (mut at, mut words) = (0, Vec::new());
    while words.len() < 4 {
        let end = at + v.get(at..)?.iter().position(|c| c.is_ascii_whitespace())?;
        words.push(std::str::from_utf8(&v[at..end]).ok()?);
        at = end + 1;
    }
    let (w, h): (u32, u32) = (words[1].parse().ok()?, words[2].parse().ok()?);
    let rgb = &v[at..];
    if words[0] != "P6" || words[3] != "255" || !(1..=8192).contains(&w) || !(1..=8192).contains(&h) || rgb.len() != (w * h * 3) as usize { return None; }
    Some(Bitmap { px: rgb.chunks_exact(3).flat_map(|p| [p[2], p[1], p[0], 255]).collect(), w, h })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_there_and_back() {
        for s in ["", "a", "ab", "abc", "abcd", "\u{0}ÿ√x"] { assert_eq!(from_base64(&base64(s.as_bytes())).unwrap(), s.as_bytes()); }
        assert_eq!(base64(b"Hello!!"), "SGVsbG8hIQ==");
        assert_eq!(from_base64("data:image/png;base64,SGVsbG8hIQ==").unwrap(), b"Hello!!");
        assert!(from_base64("no%").is_none());
    }

    #[test]
    fn kept_and_read_again() {
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let chat = crate::local::store::new_id();
        let d = std::env::temp_dir().join(format!("cosmos-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // left half red, right half blue
        let (raw, png) = (d.join("a.ppm"), d.join("out").join("a.png"));
        let mut v = b"P6\n64 32\n255\n".to_vec();
        for _ in 0..32 { for x in 0..64 { v.extend(if x < 32 { [250, 0, 0] } else { [0, 0, 250] }); } }
        std::fs::write(&raw, v).unwrap();
        let shown = finished(&chat, &raw, &png).unwrap();
        assert!(png.is_file() && shown["path"] == png.to_string_lossy().as_ref() && shown["thumb"].as_str().unwrap().starts_with("data:image/jpeg;base64,/9j/"));
        let (kept, v) = keep_file(&chat, &png).unwrap();
        assert!(kept.ends_with("2.jpg") && v["path"] == png.to_string_lossy().as_ref());
        assert!(ready(&kept));
        let b = from_ppm(&std::fs::read(raw_file(&kept)).unwrap()).unwrap();
        assert!((b.w, b.h) == (64, 32) && b.px[2] > 230 && b.px[0] < 30 && b.px[63 * 4] > 230 && b.px[63 * 4 + 2] < 30);
        assert_eq!(keep_bytes(&chat, b"nothing").unwrap_err(), NOT_READ);
        tidy();
        assert!(!raw_file(&kept).exists() && kept.exists());
        forget(&chat);
        assert!(!kept.exists() && folder("..\\x").is_none());
        std::fs::remove_dir_all(d).unwrap();
    }
}
