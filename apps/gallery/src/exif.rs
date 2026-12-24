//! Minimal, fast EXIF/TIFF reader (no WIC): date taken, camera, exposure info, orientation (with its
//! file offset so rotation can be saved losslessly in place), pixel size, and the JPEG previews that
//! RAW files carry (Samsung SRW, DNG, NEF, ARW…). Reads only the first 32 KB of a file plus whatever
//! IFDs point to, so scanning thousands of photos stays cheap.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Default, Debug, Clone)]
pub struct Exif {
    pub make: String,
    pub model: String,
    pub lens: String,
    /// Exposure time as a fraction (num, den).
    pub exposure: Option<(u32, u32)>,
    pub fnumber: Option<f32>,
    pub iso: Option<u32>,
    pub focal: Option<f32>,
    pub focal35: Option<u32>,
    pub bias: Option<f32>,
    pub flash: Option<u16>,
    /// DateTimeOriginal as local wall-clock seconds since 1970.
    pub taken: Option<i64>,
    /// EXIF orientation 1..=8 (1 = upright / absent).
    pub orientation: u16,
    /// Absolute file offset of the 2-byte orientation value and the byte order (for in-place rotation).
    pub orientation_at: Option<(u64, bool)>,
    pub width: u32,
    pub height: u32,
    /// Embedded baseline JPEG previews: (absolute offset, length).
    pub previews: Vec<(u64, u64)>,
}

impl Exif {
    /// "SAMSUNG NX300M" (model already starts with the make for many brands).
    pub fn camera(&self) -> String {
        let (m, d) = (self.make.trim(), self.model.trim());
        if d.is_empty() { m.to_string() }
        else if m.is_empty() || d.to_lowercase().starts_with(&m.to_lowercase().split_whitespace().next().unwrap_or("").to_string()) { d.to_string() }
        else { format!("{m} {d}") }
    }
}

/// Bytes read up front; EXIF of camera JPEGs fits, everything else is read on demand.
const HEAD: usize = 32 * 1024;

/// File bytes: the head is read once; anything beyond is read on demand.
struct Src { f: File, head: Vec<u8>, len: u64 }

impl Src {
    fn open(path: &Path) -> Option<Src> {
        let mut f = File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        let mut head = vec![0u8; (len as usize).min(HEAD)];
        f.read_exact(&mut head).ok()?;
        Some(Src { f, head, len })
    }
    fn get(&mut self, off: u64, n: usize) -> Option<Vec<u8>> {
        if off.checked_add(n as u64)? > self.len { return None; }
        if (off as usize) + n <= self.head.len() { return Some(self.head[off as usize..off as usize + n].to_vec()); }
        let mut v = vec![0u8; n];
        self.f.seek(SeekFrom::Start(off)).ok()?;
        self.f.read_exact(&mut v).ok()?;
        Some(v)
    }
}

struct Tiff<'a> { src: &'a mut Src, base: u64, le: bool }

impl Tiff<'_> {
    fn u16(&self, b: &[u8]) -> u16 { if self.le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) } }
    fn u32(&self, b: &[u8]) -> u32 { if self.le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) } }
}

/// One IFD entry with its raw value bytes and their absolute file offset.
struct Field { tag: u16, typ: u16, count: u32, data: Vec<u8>, at: u64 }

fn type_size(t: u16) -> usize { match t { 1 | 2 | 6 | 7 => 1, 3 | 8 => 2, 4 | 9 | 11 | 13 => 4, 5 | 10 | 12 => 8, _ => 0 } }

impl Tiff<'_> {
    fn ifd(&mut self, off: u32) -> Option<(Vec<Field>, u32)> {
        let at = self.base + off as u64;
        let nb = self.src.get(at, 2)?;
        let n = self.u16(&nb) as usize;
        if n == 0 || n > 1000 { return None; }
        let raw = self.src.get(at + 2, n * 12 + 4)?;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let e = &raw[i * 12..i * 12 + 12];
            let (tag, typ, count) = (self.u16(&e[0..2]), self.u16(&e[2..4]), self.u32(&e[4..8]));
            let size = type_size(typ).saturating_mul(count as usize);
            if size == 0 || size > 1 << 20 { continue; }
            let (data, vat) = if size <= 4 {
                (e[8..8 + size].to_vec(), at + 2 + i as u64 * 12 + 8)
            } else {
                let o = self.base + self.u32(&e[8..12]) as u64;
                match self.src.get(o, size) { Some(d) => (d, o), None => continue }
            };
            out.push(Field { tag, typ, count, data, at: vat });
        }
        let next = self.u32(&raw[n * 12..n * 12 + 4]);
        Some((out, next))
    }
    fn uint(&self, f: &Field, i: usize) -> Option<u32> {
        match f.typ {
            1 | 7 => f.data.get(i).map(|&b| b as u32),
            3 | 8 => f.data.get(i * 2..i * 2 + 2).map(|b| self.u16(b) as u32),
            4 | 9 | 13 => f.data.get(i * 4..i * 4 + 4).map(|b| self.u32(b)),
            _ => None,
        }
    }
    fn rational(&self, f: &Field) -> Option<(i64, i64)> {
        // some writers store fractions as two SHORTs
        if f.typ == 3 && f.count == 2 { return Some((self.uint(f, 0)? as i64, self.uint(f, 1)? as i64)); }
        if f.data.len() < 8 { return None; }
        let (n, d) = (self.u32(&f.data[0..4]), self.u32(&f.data[4..8]));
        Some(if f.typ == 10 { (n as i32 as i64, d as i32 as i64) } else { (n as i64, d as i64) })
    }
    fn text(f: &Field) -> String {
        let end = f.data.iter().position(|&b| b == 0).unwrap_or(f.data.len());
        String::from_utf8_lossy(&f.data[..end]).trim().to_string()
    }
}

fn parse_date(s: &str) -> Option<i64> {
    // "YYYY:MM:DD HH:MM:SS"
    let b = s.as_bytes();
    if b.len() < 19 { return None; }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<u32>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, se) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if y < 1971 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) { return None; }
    Some(galaxy_picker::index::from_civil(y as i64, mo, d, h.min(23), mi.min(59), se.min(59)))
}

/// Is this a JPEG a normal decoder can show (baseline/progressive, not lossless raw data)?
fn displayable_jpeg(src: &mut Src, off: u64, len: u64) -> bool {
    let Some(h) = src.get(off, (len as usize).min(64 * 1024)) else { return false };
    if h.len() < 4 || h[0] != 0xFF || h[1] != 0xD8 { return false; }
    let mut i = 2;
    while i + 4 <= h.len() {
        if h[i] != 0xFF { return false; }
        let m = h[i + 1];
        if matches!(m, 0xC0..=0xC2) { return true; }
        if matches!(m, 0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) { return false; }
        let l = u16::from_be_bytes([h[i + 2], h[i + 3]]) as usize;
        i += 2 + l;
    }
    false
}

fn walk(t: &mut Tiff, first: u32, ex: &mut Exif) {
    let mut queue = vec![(first, 0u8)]; // (offset, 0 = main chain / 1 = exif / 2 = sub-ifd)
    let mut seen = Vec::new();
    let mut ifd0 = true;
    let (mut big_w, mut big_h) = (0u32, 0u32);
    while let Some((off, kind)) = queue.pop() {
        if off == 0 || seen.contains(&off) || seen.len() > 24 { continue; }
        seen.push(off);
        let Some((fields, next)) = t.ifd(off) else { continue };
        if kind == 0 && next != 0 { queue.push((next, 0)); }
        let (mut jpeg_off, mut jpeg_len, mut comp, mut strip, mut strip_len, mut w, mut h) = (None, None, 0, None, None, 0, 0);
        for f in &fields {
            match f.tag {
                0x010F if ifd0 => ex.make = Tiff::text(f),
                0x0110 if ifd0 => ex.model = Tiff::text(f),
                0x0112 if ifd0 && f.typ == 3 => {
                    ex.orientation = t.uint(f, 0).unwrap_or(1) as u16;
                    ex.orientation_at = Some((f.at, t.le));
                }
                0x0132 if ex.taken.is_none() => ex.taken = parse_date(&Tiff::text(f)),
                0x0100 => w = t.uint(f, 0).unwrap_or(0),
                0x0101 => h = t.uint(f, 0).unwrap_or(0),
                0x0103 => comp = t.uint(f, 0).unwrap_or(0),
                0x0111 if f.count == 1 => strip = t.uint(f, 0),
                0x0117 if f.count == 1 => strip_len = t.uint(f, 0),
                0x0201 => jpeg_off = t.uint(f, 0),
                0x0202 => jpeg_len = t.uint(f, 0),
                0x014A => for i in 0..(f.count as usize).min(8) { if let Some(o) = t.uint(f, i) { queue.push((o, 2)); } },
                0x8769 => if let Some(o) = t.uint(f, 0) { queue.push((o, 1)); },
                0x829A => ex.exposure = t.rational(f).map(|(n, d)| (n as u32, d as u32)),
                0x829D => ex.fnumber = t.rational(f).filter(|r| r.1 != 0).map(|(n, d)| n as f32 / d as f32),
                0x8827 => ex.iso = t.uint(f, 0),
                0x9003 => if let Some(d) = parse_date(&Tiff::text(f)) { ex.taken = Some(d); },
                0x9204 => ex.bias = t.rational(f).filter(|r| r.1 != 0).map(|(n, d)| n as f32 / d as f32),
                0x9209 => ex.flash = t.uint(f, 0).map(|v| v as u16),
                0x920A => ex.focal = t.rational(f).filter(|r| r.1 != 0).map(|(n, d)| n as f32 / d as f32),
                0xA002 => ex.width = t.uint(f, 0).unwrap_or(0),
                0xA003 => ex.height = t.uint(f, 0).unwrap_or(0),
                0xA405 => ex.focal35 = t.uint(f, 0).filter(|&v| v > 0),
                0xA434 => ex.lens = Tiff::text(f),
                _ => {}
            }
        }
        if kind == 0 && ifd0 { ifd0 = false; }
        if kind != 1 && (w as u64) * (h as u64) > big_w as u64 * big_h as u64 { (big_w, big_h) = (w, h); }
        let cand = match (jpeg_off, jpeg_len, comp, strip, strip_len) {
            (Some(o), Some(l), ..) => Some((o, l)),
            (_, _, 6 | 7, Some(o), Some(l)) => Some((o, l)),
            _ => None,
        };
        if let Some((o, l)) = cand {
            let abs = t.base + o as u64;
            if l > 1024 && abs + l as u64 <= t.src.len && displayable_jpeg(t.src, abs, l as u64) { ex.previews.push((abs, l as u64)); }
        }
    }
    // RAW: the largest image IFD is the sensor size; EXIF PixelX/YDimension may describe a preview
    if big_w as u64 * big_h as u64 > ex.width as u64 * ex.height as u64 { (ex.width, ex.height) = (big_w, big_h); }
    // largest preview first
    ex.previews.sort_by_key(|p| std::cmp::Reverse(p.1));
}

/// Read EXIF from a JPEG or TIFF-based file (incl. most RAW formats). PNG gives its size only.
pub fn read(path: &Path) -> Option<Exif> {
    let mut src = Src::open(path)?;
    let mut ex = Exif { orientation: 1, ..Default::default() };
    let h: Vec<u8> = src.head[..src.head.len().min(32)].to_vec();
    if h.len() >= 4 && h[0] == 0xFF && h[1] == 0xD8 {
        // JPEG: walk the markers for APP1 "Exif" and the frame header (size)
        let mut i = 2u64;
        let mut tiff_at = None;
        let (mut w, mut hh) = (0, 0);
        while let Some(m) = src.get(i, 4) {
            if m[0] != 0xFF { break; }
            if m[1] == 0xFF { i += 1; continue; } // fill byte before a marker
            let (mk, len) = (m[1], u16::from_be_bytes([m[2], m[3]]) as u64);
            if len < 2 { break; } // damaged
            if mk == 0xE1 && tiff_at.is_none() {
                if let Some(id) = src.get(i + 4, 6) { if &id == b"Exif\0\0" { tiff_at = Some(i + 10); } }
            }
            if matches!(mk, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF) {
                if let Some(s) = src.get(i + 5, 4) { hh = u16::from_be_bytes([s[0], s[1]]) as u32; w = u16::from_be_bytes([s[2], s[3]]) as u32; }
                break;
            }
            if mk == 0xDA || mk == 0xD9 { break; }
            i += 2 + len;
        }
        if let Some(base) = tiff_at { tiff(&mut src, base, &mut ex); }
        // the frame header is the truth for JPEGs (EXIF sizes are often missing or stale)
        if w > 0 { ex.width = w; ex.height = hh; }
        ex.previews.clear();
        return Some(ex);
    }
    if h.len() >= 8 && (&h[0..4] == b"II*\0" || &h[0..4] == b"MM\0*") {
        tiff(&mut src, 0, &mut ex);
        return Some(ex);
    }
    if h.len() >= 24 && &h[0..8] == b"\x89PNG\r\n\x1a\n" {
        ex.width = u32::from_be_bytes([h[16], h[17], h[18], h[19]]);
        ex.height = u32::from_be_bytes([h[20], h[21], h[22], h[23]]);
        return Some(ex);
    }
    None
}

fn tiff(src: &mut Src, base: u64, ex: &mut Exif) {
    let Some(hd) = src.get(base, 8) else { return };
    let le = &hd[0..2] == b"II";
    let mut t = Tiff { src, base, le };
    let first = t.u32(&hd[4..8]);
    walk(&mut t, first, ex);
}

/// Bytes of an embedded JPEG (offset, length) inside a RAW file.
pub fn preview_bytes(path: &Path, (off, len): (u64, u64)) -> Option<Vec<u8>> {
    let mut f = File::open(path).ok()?;
    if off.checked_add(len)? > f.metadata().ok()?.len() { return None; } // cut off since it was listed
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut v = vec![0u8; len as usize];
    f.read_exact(&mut v).ok()?;
    Some(v)
}

/// Find displayable JPEGs anywhere in a file by their markers (RAW formats that keep the preview
/// outside the standard TIFF tags, e.g. in maker notes). Largest first. Files over 96 MB are skipped.
pub fn find_embedded_jpegs(path: &Path) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    if std::fs::metadata(path).map(|m| m.len() > 96 << 20).unwrap_or(true) { return out; }
    let Ok(d) = std::fs::read(path) else { return out };
    let mut i = 0;
    while i + 3 < d.len() {
        if d[i] == 0xFF && d[i + 1] == 0xD8 && d[i + 2] == 0xFF {
            if let Some(len) = jpeg_len(&d[i..]) {
                if len > 16 * 1024 { out.push((i as u64, len as u64)); }
                i += len;
                continue;
            }
        }
        i += 1;
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.1));
    out
}

/// Length of a baseline/progressive JPEG starting at `d[0]` (None if it isn't one or is cut off).
fn jpeg_len(d: &[u8]) -> Option<usize> {
    let mut i = 2;
    let mut frame = false;
    loop {
        if i + 2 > d.len() || d[i] != 0xFF { return None; }
        let m = d[i + 1];
        match m {
            0xFF => { i += 1; continue; }
            0xD9 => return frame.then_some(i + 2),
            0xD0..=0xD7 | 0x01 => { i += 2; continue; }
            _ => {}
        }
        if i + 4 > d.len() { return None; }
        let l = u16::from_be_bytes([d[i + 2], d[i + 3]]) as usize;
        if l < 2 { return None; }
        match m {
            0xC0..=0xC2 => frame = true,
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None, // lossless / hierarchical: raw data, not a picture
            _ => {}
        }
        if m == 0xDA {
            // entropy-coded data runs until the next marker that isn't stuffing or a restart
            let mut j = i + 2 + l;
            while j + 1 < d.len() {
                if d[j] == 0xFF && d[j + 1] != 0 && !(0xD0..=0xD7).contains(&d[j + 1]) && d[j + 1] != 0xFF { break; }
                j += 1;
            }
            i = j;
            continue;
        }
        i += 2 + l;
    }
}

/// Write a new EXIF orientation value in place (lossless rotation of JPEG/TIFF files).
pub fn patch_orientation(path: &Path, at: u64, le: bool, value: u16) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(at))?;
    f.write_all(&if le { value.to_le_bytes() } else { value.to_be_bytes() })
}

/// The file's metadata after an edit, with a last-write second that differs from `old`: sizes stay the
/// same when rotating, so two turns within one second would otherwise share one cached thumbnail.
pub fn newer_than(path: &Path, old: i64) -> std::io::Result<std::fs::Metadata> {
    let md = std::fs::metadata(path)?;
    if galaxy_picker::index::unix_of(md.modified()?) != old { return Ok(md); }
    let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(old.max(0) as u64 + 1);
    let _ = std::fs::OpenOptions::new().write(true).open(path).and_then(|f| f.set_modified(t));
    std::fs::metadata(path)
}

/// Video facts from the MP4/MOV header ("moov/mvhd" and the first video "tkhd"):
/// (duration seconds, creation time unix secs UTC, width, height). Reads only box headers.
pub fn mp4_info(path: &Path) -> Option<(f32, i64, u32, u32)> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    // find "moov" at the top level (it may be at the end of the file)
    let (moov_at, moov_len) = loop {
        if pos.checked_add(8)? > len { return None; }
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut hdr[..8]).ok()?;
        let mut size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let mut head = 8;
        if size == 1 { f.read_exact(&mut hdr[8..16]).ok()?; size = u64::from_be_bytes(hdr[8..16].try_into().ok()?); head = 16; }
        if size == 0 { size = len - pos; }
        if size < head { return None; }
        if &hdr[4..8] == b"moov" { break (pos + head, size - head); }
        pos = pos.checked_add(size)?;
    };
    // cut off (still being copied or recorded) or damaged
    if moov_len > 64 << 20 || moov_at + moov_len > len { return None; }
    let mut moov = vec![0u8; moov_len as usize];
    f.seek(SeekFrom::Start(moov_at)).ok()?;
    f.read_exact(&mut moov).ok()?;
    let (mut dur, mut created, mut w, mut h) = (0.0f32, 0i64, 0u32, 0u32);
    let be32 = |b: &[u8], o: usize| b.get(o..o + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0);
    let be64 = |b: &[u8], o: usize| b.get(o..o + 8).map(|s| u64::from_be_bytes(s.try_into().unwrap())).unwrap_or(0);
    // depth-first over container boxes we care about
    let mut stack = vec![(0usize, moov.len())];
    while let Some((mut p, end)) = stack.pop() {
        while p + 8 <= end {
            let size = be32(&moov, p) as usize;
            let typ = &moov[p + 4..p + 8];
            if size < 8 || p + size > end { break; }
            let body = p + 8;
            match typ {
                b"mvhd" => {
                    let (ct, ts, d) = if moov.get(body) == Some(&1) { (be64(&moov, body + 4) as i64, be32(&moov, body + 20), Some(be64(&moov, body + 24)).filter(|d| *d != u64::MAX).unwrap_or(0) as f64) }
                                      else { (be32(&moov, body + 4) as i64, be32(&moov, body + 12), Some(be32(&moov, body + 16)).filter(|d| *d != u32::MAX).unwrap_or(0) as f64) };
                    // all ones = unknown length
                    if ts > 0 { dur = (d / ts as f64) as f32; }
                    if ct > 0 { created = ct.saturating_sub(2_082_844_800); } // 1904 -> 1970
                }
                b"trak" => stack.push((body, p + size)),
                b"tkhd" if w == 0 => {
                    let o = body + if moov.get(body) == Some(&1) { 88 } else { 76 };
                    let (mut tw, mut th) = (be32(&moov, o) >> 16, be32(&moov, o + 4) >> 16);
                    // the 3×3 matrix sits before the size; a = 0 and b ≠ 0 is a quarter turn (phones held upright)
                    if be32(&moov, o - 36) == 0 && be32(&moov, o - 32) != 0 { std::mem::swap(&mut tw, &mut th); }
                    if tw > 0 && th > 0 { w = tw; h = th; }
                }
                _ => {}
            }
            p += size;
        }
    }
    Some((dur, created, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("galaxy-exif-{}-{name}", std::process::id()));
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn mp4b(typ: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend(typ);
        v.extend(body);
        v
    }

    fn mvhd(scale: u32, len: u32) -> Vec<u8> {
        let mut b = vec![0u8; 100];
        b[12..16].copy_from_slice(&scale.to_be_bytes());
        b[16..20].copy_from_slice(&len.to_be_bytes());
        mp4b(b"mvhd", &b)
    }

    fn tkhd(w: u32, h: u32, turned: bool) -> Vec<u8> {
        let mut b = vec![0u8; 84];
        let one = 0x10000u32.to_be_bytes();
        if turned { b[44..48].copy_from_slice(&one); } else { b[40..44].copy_from_slice(&one); }
        b[76..80].copy_from_slice(&(w << 16).to_be_bytes());
        b[80..84].copy_from_slice(&(h << 16).to_be_bytes());
        mp4b(b"trak", &mp4b(b"tkhd", &b))
    }

    fn info(name: &str, moov: Vec<u8>) -> Option<(f32, i64, u32, u32)> {
        let p = temp(name, &moov);
        let r = mp4_info(&p);
        std::fs::remove_file(p).unwrap();
        r
    }

    #[test]
    fn video_facts() {
        let r = info("ok.mp4", mp4b(b"moov", &[mvhd(1000, 2500), tkhd(1920, 1080, false)].concat())).unwrap();
        assert_eq!((r.0, r.2, r.3), (2.5, 1920, 1080));
        let r = info("up.mp4", mp4b(b"moov", &[mvhd(1000, u32::MAX), tkhd(1920, 1080, true)].concat())).unwrap();
        assert_eq!((r.0, r.2, r.3), (0.0, 1080, 1920));
    }

    #[test]
    fn damaged_videos() {
        // the box ends right after its name
        assert_eq!(info("a.mp4", mp4b(b"moov", &mp4b(b"mvhd", &[]))), Some((0.0, 0, 0, 0)));
        assert_eq!(info("b.mp4", mp4b(b"moov", &mp4b(b"trak", &mp4b(b"tkhd", &[])))), Some((0.0, 0, 0, 0)));
        // 64-bit sizes that wrap around to an earlier box
        let mut d = mp4b(b"free", &[0; 8]);
        d.extend([0, 0, 0, 1]);
        d.extend(b"free");
        d.extend((u64::MAX - 15).to_be_bytes());
        assert_eq!(info("c.mp4", d), None);
        // the header says more than the file has
        let mut d = 60_000_000u32.to_be_bytes().to_vec();
        d.extend(b"moov");
        assert_eq!(info("d.mp4", d), None);
    }

    #[test]
    fn preview_longer_than_the_file() {
        let p = temp("p.srw", &[0; 100]);
        assert!(preview_bytes(&p, (50, u32::MAX as u64)).is_none());
        assert!(preview_bytes(&p, (u64::MAX, 10)).is_none());
        assert_eq!(preview_bytes(&p, (50, 50)).map(|b| b.len()), Some(50));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn turning_twice_within_a_second_changes_the_time() {
        let p = temp("t.jpg", b"x");
        let first = galaxy_picker::index::unix_of(std::fs::metadata(&p).unwrap().modified().unwrap());
        let md = newer_than(&p, first).unwrap();
        assert_eq!(galaxy_picker::index::unix_of(md.modified().unwrap()), first + 1);
        assert_eq!(newer_than(&p, first).unwrap().modified().unwrap(), md.modified().unwrap());
        std::fs::remove_file(p).unwrap();
    }
}
