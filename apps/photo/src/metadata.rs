//! Camera data in exports: copies the date, camera, lens and exposure from the original photo into
//! the finished JPEG, PNG or TIFF. Pure Rust on finished files (tested on the build machine).
//!
//! Only a fixed list of tags is copied. Location (GPS), serial numbers, owner names, thumbnails and
//! maker notes stay out: exports are what gets shared.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::exif::{Meta, R, size_of};

/// One EXIF value, little endian.
#[derive(Clone, Debug, PartialEq)]
struct Tag { tag: u16, typ: u16, count: u32, data: Vec<u8> }

impl Tag {
    fn short(tag: u16, v: u16) -> Tag { Tag { tag, typ: 3, count: 1, data: v.to_le_bytes().to_vec() } }
    fn long(tag: u16, v: u32) -> Tag { Tag { tag, typ: 4, count: 1, data: v.to_le_bytes().to_vec() } }
    fn ratio(tag: u16, n: u32, d: u32) -> Tag { Tag { tag, typ: 5, count: 1, data: [n.to_le_bytes(), d.to_le_bytes()].concat() } }
    fn ascii(tag: u16, s: &str) -> Tag {
        let mut data: Vec<u8> = s.trim().bytes().collect();
        data.push(0);
        Tag { tag, typ: 2, count: data.len() as u32, data }
    }
}

/// The camera data to write: main image tags and Exif tags.
#[derive(Clone, Debug, Default)]
pub struct Camera { main: Vec<Tag>, exif: Vec<Tag> }

const MAKE: u16 = 0x010F;
const MODEL: u16 = 0x0110;
const DATE_CHANGED: u16 = 0x0132;
const DATE_TAKEN: u16 = 0x9003;
const EXIF_IFD: u16 = 0x8769;

/// Exposure time, f-number, program, ISO (and its kind), dates with time zone and fractions, shutter,
/// aperture, exposure correction, widest aperture, distance, metering, light, flash, focal length,
/// exposure mode, white balance, 35 mm focal length, lens range, maker and model.
const EXIF_TAGS: &[u16] = &[0x829A, 0x829D, 0x8822, 0x8827, 0x8830, 0x8831, 0x8832, DATE_TAKEN, 0x9004, 0x9010, 0x9011, 0x9012, 0x9201, 0x9202, 0x9204,
    0x9205, 0x9206, 0x9207, 0x9208, 0x9209, 0x920A, 0x9290, 0x9291, 0x9292, 0xA402, 0xA403, 0xA405, 0xA432, 0xA433, 0xA434];

impl Camera {
    /// From the original photo; what its file doesn't say is filled in from `meta` (HEIC and raws
    /// that Windows decoded).
    pub fn of_photo(photo: &Path, meta: &Meta) -> Camera {
        let mut c = std::fs::File::open(photo).ok()
            .and_then(|f| unsafe { memmap2::Mmap::map(&f) }.ok())
            .and_then(|m| find_exif(&m).map(read)).unwrap_or_default();
        c.fill(meta);
        c
    }

    pub fn is_empty(&self) -> bool { self.main.is_empty() && self.exif.is_empty() }

    fn fill(&mut self, m: &Meta) {
        fn add(v: &mut Vec<Tag>, t: Tag) { if !v.iter().any(|x| x.tag == t.tag) { v.push(t); } }
        for (tag, s) in [(MAKE, &m.make), (MODEL, &m.model)] { if !s.trim().is_empty() { add(&mut self.main, Tag::ascii(tag, s)); } }
        if !m.lens.trim().is_empty() { add(&mut self.exif, Tag::ascii(0xA434, &m.lens)); }
        if m.exposure > 0.0 {
            let t = if m.exposure < 0.5 { Tag::ratio(0x829A, 1, (1.0 / m.exposure).round() as u32) } else { Tag::ratio(0x829A, (m.exposure * 10.0).round() as u32, 10) };
            add(&mut self.exif, t);
        }
        if m.fnumber > 0.0 { add(&mut self.exif, Tag::ratio(0x829D, (m.fnumber * 10.0).round() as u32, 10)); }
        if m.focal > 0.0 { add(&mut self.exif, Tag::ratio(0x920A, (m.focal * 10.0).round() as u32, 10)); }
        if m.iso > 0 && m.iso <= 65535 { add(&mut self.exif, Tag::short(0x8827, m.iso as u16)); }
    }

    fn exif_ifd(&self, w: u32, h: u32) -> Vec<Tag> {
        let mut v = self.exif.clone();
        v.push(Tag { tag: 0x9000, typ: 7, count: 4, data: b"0232".to_vec() });
        v.push(Tag::short(0xA001, 1)); // sRGB
        v.push(Tag::long(0xA002, w));
        v.push(Tag::long(0xA003, h));
        v
    }

    /// A complete little-endian EXIF block (for JPEG and PNG). The exported picture is upright.
    fn block(&self, w: u32, h: u32) -> Vec<u8> {
        let mut main = self.main.clone();
        main.extend([Tag::short(0x0112, 1), Tag::ratio(0x011A, 300, 1), Tag::ratio(0x011B, 300, 1), Tag::short(0x0128, 2), Tag::long(EXIF_IFD, 0)]);
        // the pointer's size doesn't change the layout, so measure first, then fill it in
        let exif_at = 8 + ifd(&mut main, 8).len() as u32;
        if let Some(t) = main.iter_mut().find(|t| t.tag == EXIF_IFD) { t.data = exif_at.to_le_bytes().to_vec(); }
        let mut out = b"II\x2A\0\x08\0\0\0".to_vec();
        out.extend(ifd(&mut main, 8));
        out.extend(ifd(&mut self.exif_ifd(w, h), exif_at));
        out
    }
}

/// Serialize a directory that will sit at file offset `at` (even length, no next directory).
fn ifd(tags: &mut [Tag], at: u32) -> Vec<u8> {
    tags.sort_by_key(|t| t.tag);
    let head = 2 + tags.len() * 12 + 4;
    let mut out = (tags.len() as u16).to_le_bytes().to_vec();
    let mut extra: Vec<u8> = Vec::new();
    for t in tags.iter() {
        out.extend(t.tag.to_le_bytes());
        out.extend(t.typ.to_le_bytes());
        out.extend(t.count.to_le_bytes());
        if t.data.len() <= 4 {
            let mut v = t.data.clone();
            v.resize(4, 0);
            out.extend(v);
        } else {
            out.extend((at + (head + extra.len()) as u32).to_le_bytes());
            extra.extend(&t.data);
            if extra.len() % 2 == 1 { extra.push(0); }
        }
    }
    out.extend([0; 4]);
    out.extend(extra);
    out
}

// ------------------------------------------------------------------------------------------- reading

/// The TIFF-structured EXIF data inside a photo file.
fn find_exif(b: &[u8]) -> Option<&[u8]> {
    const PRE: &[u8] = b"Exif\0\0";
    let be32 = |o: usize| b.get(o..o + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize);
    if b.starts_with(b"\xFF\xD8") {
        let mut o = 2;
        while let Some(&[0xFF, m, hi, lo]) = b.get(o..o + 4) {
            if m == 0xDA { return None; }
            let len = u16::from_be_bytes([hi, lo]) as usize;
            let seg = b.get(o + 4..o + 2 + len)?;
            if m == 0xE1 && seg.starts_with(PRE) { return Some(&seg[PRE.len()..]); }
            o += 2 + len;
        }
        return None;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut o = 8;
        while let Some(len) = be32(o) {
            match b.get(o + 4..o + 8)? { b"eXIf" => return b.get(o + 8..o + 8 + len), b"IEND" => return None, _ => {} }
            o += 12 + len;
        }
        return None;
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        let mut o = 12;
        while let Some(s) = b.get(o + 4..o + 8) {
            let len = u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize;
            if &b[o..o + 4] == b"EXIF" { let d = b.get(o + 8..o + 8 + len)?; return Some(d.strip_prefix(PRE).unwrap_or(d)); }
            o += 8 + len + len % 2;
        }
        return None;
    }
    // TIFF and most raws (some use their own number after II/MM)
    if b.starts_with(b"II") || b.starts_with(b"MM") { return Some(b); }
    // HEIC, Fujifilm and other containers: the block is stored whole somewhere inside
    let at = b.windows(10).position(|w| w[0] == b'E' && w.starts_with(PRE) && (&w[6..] == b"II\x2A\0" || &w[6..] == b"MM\0\x2A"))?;
    Some(&b[at + PRE.len()..])
}

fn read(b: &[u8]) -> Camera {
    let mut c = Camera::default();
    let r = R { b, le: b.starts_with(b"II") };
    let Some(first) = r.u32(4) else { return c };
    let main = read_ifd(&r, first as usize);
    let exif = main.iter().find(|t| t.tag == EXIF_IFD).filter(|t| t.data.len() == 4)
        .map(|t| read_ifd(&r, u32::from_le_bytes([t.data[0], t.data[1], t.data[2], t.data[3]]) as usize)).unwrap_or_default();
    // DNGs may keep the exposure and date taken in the main directory
    for t in exif.into_iter().chain(main.iter().cloned()) {
        if EXIF_TAGS.contains(&t.tag) && !c.exif.iter().any(|x| x.tag == t.tag) { c.exif.push(t); }
    }
    // the file's "changed" date only stands in when the date taken is unknown
    let dated = c.exif.iter().any(|t| t.tag == DATE_TAKEN);
    c.main = main.into_iter().filter(|t| t.tag == MAKE || t.tag == MODEL || (t.tag == DATE_CHANGED && !dated)).collect();
    c
}

fn read_ifd(r: &R, off: usize) -> Vec<Tag> {
    let mut v: Vec<Tag> = Vec::new();
    let n = r.u16(off).unwrap_or(0) as usize;
    if n > 1000 { return v; }
    for e in (0..n).map(|i| off + 2 + i * 12) {
        let (Some(tag), Some(typ), Some(count)) = (r.u16(e), r.u16(e + 2), r.u32(e + 4)) else { break };
        let len = size_of(typ) * count as usize;
        // everything on our list is small; a bigger value is a broken file
        if !(1..=13).contains(&typ) || len == 0 || len > 1024 { continue; }
        let at = if len <= 4 { e + 8 } else { r.u32(e + 8).unwrap_or(0) as usize };
        let Some(raw) = r.b.get(at..at + len) else { continue };
        let mut data = raw.to_vec();
        if !r.le {
            // rationals are two 32-bit numbers
            let unit = match typ { 3 | 8 => 2, 4 | 5 | 9 | 10 | 11 | 13 => 4, 12 => 8, _ => 1 };
            for u in data.chunks_mut(unit) { u.reverse(); }
        }
        if !v.iter().any(|t| t.tag == tag) { v.push(Tag { tag, typ, count, data }); }
    }
    v
}

// ------------------------------------------------------------------------------------------- writing

/// Add the camera data to a finished export of `w` × `h` pixels. On an error the file is unchanged.
pub fn write(file: &Path, cam: &Camera, w: u32, h: u32) -> std::io::Result<()> {
    let mut head = [0u8; 8];
    std::fs::File::open(file)?.read_exact(&mut head)?;
    if head.starts_with(b"\xFF\xD8") {
        let b = std::fs::read(file)?;
        // after the JFIF header, before everything else
        let at = if b.get(2..4) == Some(&[0xFF, 0xE0]) && b.len() > 6 { 4 + u16::from_be_bytes([b[4], b[5]]) as usize } else { 2 };
        let ex = cam.block(w, h);
        let mut seg = vec![0xFF, 0xE1];
        seg.extend(u16::try_from(ex.len() + 8).map_err(std::io::Error::other)?.to_be_bytes());
        seg.extend(b"Exif\0\0");
        seg.extend(ex);
        splice(file, &b, at, &seg)
    } else if &head == b"\x89PNG\r\n\x1a\n" {
        let b = std::fs::read(file)?;
        let ex = cam.block(w, h);
        let mut chunk = (ex.len() as u32).to_be_bytes().to_vec();
        chunk.extend(b"eXIf");
        chunk.extend(ex);
        chunk.extend(crc32(&chunk[4..]).to_be_bytes());
        splice(file, &b, 8 + 25, &chunk) // right after the fixed-size IHDR
    } else if head.starts_with(b"II\x2A\0") {
        write_tiff(file, cam, w, h)
    } else {
        Err(std::io::Error::other("unknown file structure"))
    }
}

/// Write `b` with `add` inserted at `at`, through a second file so a full disk can't damage the export.
fn splice(file: &Path, b: &[u8], at: usize, add: &[u8]) -> std::io::Result<()> {
    if at > b.len() { return Err(std::io::Error::other("the file is too short")); }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".meta");
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        for part in [&b[..at], add, &b[at..]] { f.write_all(part)?; }
        drop(f);
        std::fs::rename(&tmp, file)
    })();
    if r.is_err() { let _ = std::fs::remove_file(&tmp); }
    r
}

/// Append an Exif directory and a new main directory, then point the header at it. The picture data
/// stays where it is, so a 120 MB TIFF needs neither the memory nor the time of a rewrite.
fn write_tiff(file: &Path, cam: &Camera, w: u32, h: u32) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(file)?;
    let old_len = f.metadata()?.len();
    let mut b4 = [0u8; 4];
    f.seek(SeekFrom::Start(4))?;
    f.read_exact(&mut b4)?;
    f.seek(SeekFrom::Start(u32::from_le_bytes(b4) as u64))?;
    let mut n = [0u8; 2];
    f.read_exact(&mut n)?;
    let mut old = vec![0u8; u16::from_le_bytes(n) as usize * 12];
    f.read_exact(&mut old)?;

    let exif_at = u32::try_from(old_len + old_len % 2).map_err(std::io::Error::other)?;
    let mut add = vec![0u8; (old_len % 2) as usize];
    add.extend(ifd(&mut cam.exif_ifd(w, h), exif_at));
    let main_at = exif_at.checked_add(add.len() as u32).ok_or_else(|| std::io::Error::other("the file is too big"))? - (old_len % 2) as u32;

    // existing entries are kept as they are (their values or offsets stay valid)
    let mut new = cam.main.clone();
    new.push(Tag::long(EXIF_IFD, exif_at));
    new.retain(|t| !old.chunks(12).any(|e| u16::from_le_bytes([e[0], e[1]]) == t.tag));
    let count = old.len() / 12 + new.len();
    let mut entries: Vec<[u8; 12]> = old.chunks(12).map(|e| e.try_into().unwrap()).collect();
    let mut extra: Vec<u8> = Vec::new();
    for t in &new {
        let mut e = [0u8; 12];
        e[0..2].copy_from_slice(&t.tag.to_le_bytes());
        e[2..4].copy_from_slice(&t.typ.to_le_bytes());
        e[4..8].copy_from_slice(&t.count.to_le_bytes());
        if t.data.len() <= 4 { e[8..8 + t.data.len()].copy_from_slice(&t.data); } else {
            e[8..12].copy_from_slice(&(main_at + (2 + count * 12 + 4 + extra.len()) as u32).to_le_bytes());
            extra.extend(&t.data);
            if extra.len() % 2 == 1 { extra.push(0); }
        }
        entries.push(e);
    }
    entries.sort_by_key(|e| u16::from_le_bytes([e[0], e[1]]));
    add.extend((count as u16).to_le_bytes());
    for e in &entries { add.extend(e); }
    add.extend([0; 4]);
    add.extend(extra);

    let r = (|| {
        f.seek(SeekFrom::Start(old_len))?;
        f.write_all(&add)?;
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&main_at.to_le_bytes())
    })();
    if r.is_err() {
        let _ = f.seek(SeekFrom::Start(4)).and_then(|_| f.write_all(&b4));
        let _ = f.set_len(old_len);
    }
    r
}

/// PNG chunk checksum.
fn crc32(b: &[u8]) -> u32 {
    !b.iter().fold(!0u32, |mut c, &x| {
        c ^= x as u32;
        for _ in 0..8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; }
        c
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tag(v: &[Tag], t: u16) -> Option<&[u8]> { v.iter().find(|x| x.tag == t).map(|x| &x.data[..]) }

    #[test]
    fn crc_matches_png() { assert_eq!(crc32(b"IEND"), 0xAE42_6082); }

    /// Big-endian input is converted, private tags are dropped, and what we write reads back the same.
    #[test]
    fn copies_only_listed_tags() {
        let mut b = b"MM\0\x2A\0\0\0\x08".to_vec();
        let put = |b: &mut Vec<u8>, es: &[(u16, u16, u32, u32)]| {
            b.extend((es.len() as u16).to_be_bytes());
            for (t, ty, c, v) in es { b.extend(t.to_be_bytes()); b.extend(ty.to_be_bytes()); b.extend(c.to_be_bytes()); b.extend(v.to_be_bytes()); }
            b.extend([0; 4]);
        };
        put(&mut b, &[(MAKE, 2, 8, 100), (0x8769, 4, 1, 50), (0x8825, 4, 1, 50)]); // 8..50
        put(&mut b, &[(0x829A, 5, 1, 108), (0x8827, 3, 1, 400 << 16), (0xA431, 2, 4, 0x3132_3300)]); // 50..92
        b.resize(100, 0);
        b.extend(b"SAMSUNG\0");
        b.extend(1u32.to_be_bytes());
        b.extend(250u32.to_be_bytes());
        let c = read(find_exif(&b).unwrap());
        assert_eq!(tag(&c.main, MAKE), Some(&b"SAMSUNG\0"[..]));
        assert_eq!(c.main.len(), 1, "no GPS pointer");
        assert_eq!(tag(&c.exif, 0x829A), Some(&[1, 0, 0, 0, 250, 0, 0, 0][..]));
        assert_eq!(tag(&c.exif, 0x8827), Some(&400u16.to_le_bytes()[..]));
        assert_eq!(tag(&c.exif, 0xA431), None, "no serial number");
        let again = read(&c.block(10, 20));
        assert_eq!(again.exif, c.exif);
        assert_eq!(again.main, c.main);
    }

    #[test]
    fn broken_files_dont_panic() {
        for b in [&b""[..], b"II", b"II\x2A\0\xFF\xFF\xFF\xFF", b"\xFF\xD8\xFF\xE1\0\0", b"\xFF\xD8\xFF\xE1\xFF\xFFExif", b"RIFF\0\0\0\0WEBPEXIF\xFF\xFF\xFF\xFF", b"\x89PNG\r\n\x1a\n\xFF\xFF\xFF\xFFeXIf"] {
            if let Some(e) = find_exif(b) { read(e); }
        }
    }
}
