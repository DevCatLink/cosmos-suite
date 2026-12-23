//! Camera metadata (EXIF) and a minimal TIFF walker for raw files: camera, lens, exposure and the
//! embedded JPEG previews. Pure Rust, no Windows APIs (unit-tested on the build machine).

#[derive(Clone, Debug, Default)]
pub struct Meta {
    pub make: String,
    pub model: String,
    pub lens: String,
    /// Samsung makernote LensType (picks the lens profile automatically).
    pub lens_type: Option<u16>,
    pub focal: f32,
    pub iso: u32,
    pub exposure: f32,
    pub fnumber: f32,
}

impl Meta {
    /// "SAMSUNG NX300M · 20–50 mm @ 35 mm · f/5.6 · 1/250 · ISO 200" (only what's known).
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        let cam = format!("{} {}", self.make.trim(), self.model.trim()).trim().to_string();
        if !cam.is_empty() { parts.push(cam); }
        if self.focal > 0.0 { parts.push(format!("{:.0} mm", self.focal)); }
        if self.fnumber > 0.0 { parts.push(format!("f/{:.1}", self.fnumber).replace(".0", "")); }
        if self.exposure > 0.0 {
            parts.push(if self.exposure >= 0.5 { format!("{:.1} s", self.exposure).replace(".0", "") } else { format!("1/{:.0}", 1.0 / self.exposure) });
        }
        if self.iso > 0 { parts.push(format!("ISO {}", self.iso)); }
        parts.join(" · ")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub meta: Meta,
    pub orientation: u16,
    /// Embedded JPEGs: (offset, length).
    pub jpegs: Vec<(usize, usize)>,
}

pub(crate) struct R<'a> { pub b: &'a [u8], pub le: bool }
impl R<'_> {
    pub fn u16(&self, o: usize) -> Option<u16> {
        let s = self.b.get(o..o + 2)?;
        Some(if self.le { u16::from_le_bytes([s[0], s[1]]) } else { u16::from_be_bytes([s[0], s[1]]) })
    }
    pub fn u32(&self, o: usize) -> Option<u32> {
        let s = self.b.get(o..o + 4)?;
        Some(if self.le { u32::from_le_bytes([s[0], s[1], s[2], s[3]]) } else { u32::from_be_bytes([s[0], s[1], s[2], s[3]]) })
    }
}

struct Entry { tag: u16, typ: u16, count: u32, at: usize }

pub fn parse(b: &[u8]) -> Option<Info> {
    let le = match b.get(0..2)? { b"II" => true, b"MM" => false, _ => return None };
    let r = R { b, le };
    let mut info = Info { orientation: 1, ..Default::default() };
    let first = r.u32(4)? as usize;
    let mut seen = std::collections::HashSet::new();
    walk(&r, first, &mut info, &mut seen, 0, true);
    info.jpegs.retain(|&(o, l)| l > 64 && o + l <= b.len() && b[o] == 0xFF && b[o + 1] == 0xD8);
    info.jpegs.sort();
    info.jpegs.dedup();
    Some(info)
}

pub(crate) fn size_of(typ: u16) -> usize { match typ { 3 | 8 => 2, 4 | 9 | 11 | 13 => 4, 5 | 10 | 12 => 8, _ => 1 } }

fn walk(r: &R, mut off: usize, info: &mut Info, seen: &mut std::collections::HashSet<usize>, depth: u32, chain: bool) {
    while off != 0 && off < r.b.len() && depth < 6 && seen.insert(off) && seen.len() < 64 {
        let Some(n) = r.u16(off) else { return };
        if n == 0 || n > 1000 { return; }
        let mut es = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            let e = off + 2 + i * 12;
            let (Some(tag), Some(typ), Some(count)) = (r.u16(e), r.u16(e + 2), r.u32(e + 4)) else { return };
            let bytes = size_of(typ) * count as usize;
            let at = if bytes <= 4 { e + 8 } else { r.u32(e + 8).unwrap_or(0) as usize };
            es.push(Entry { tag, typ, count, at });
        }
        let val = |e: &Entry, i: usize| -> Option<f64> {
            let p = e.at + i * size_of(e.typ);
            Some(match e.typ {
                3 => r.u16(p)? as f64,
                8 => r.u16(p)? as i16 as f64,
                4 | 13 => r.u32(p)? as f64,
                9 => r.u32(p)? as i32 as f64,
                5 => { let d = r.u32(p + 4)?; if d == 0 { return None } r.u32(p)? as f64 / d as f64 }
                10 => { let d = r.u32(p + 4)? as i32; if d == 0 { return None } r.u32(p)? as i32 as f64 / d as f64 }
                1 | 7 => *r.b.get(p)? as f64,
                _ => return None,
            })
        };
        let text = |e: &Entry| -> String {
            r.b.get(e.at..e.at + e.count as usize).map(|s| String::from_utf8_lossy(s).trim_end_matches('\0').trim().to_string()).unwrap_or_default()
        };
        let find = |t: u16| es.iter().find(|e| e.tag == t);
        let mut compression = 0.0;
        for e in &es {
            match e.tag {
                0x010F if info.meta.make.is_empty() => info.meta.make = text(e),
                0x0110 if info.meta.model.is_empty() => info.meta.model = text(e),
                0x0112 if depth == 0 => info.orientation = val(e, 0).unwrap_or(1.0) as u16,
                0x0103 => compression = val(e, 0).unwrap_or(0.0),
                0x829A => info.meta.exposure = val(e, 0).unwrap_or(0.0) as f32,
                0x829D => info.meta.fnumber = val(e, 0).unwrap_or(0.0) as f32,
                0x8827 => info.meta.iso = val(e, 0).unwrap_or(0.0) as u32,
                0x920A => info.meta.focal = val(e, 0).unwrap_or(0.0) as f32,
                0xA434 => info.meta.lens = text(e),
                0xA003 if depth >= 2 => info.meta.lens_type = val(e, 0).map(|v| v as u16), // Samsung makernote LensType
                0x0201 => {
                    if let (Some(o), Some(l)) = (val(e, 0), find(0x0202).and_then(|l| val(l, 0))) { info.jpegs.push((o as usize, l as usize)); }
                }
                _ => {}
            }
        }
        // a JPEG-compressed strip image (Samsung stores its big preview like this)
        if compression == 6.0 || compression == 7.0 {
            if let (Some(o), Some(l)) = (find(0x0111).and_then(|e| (e.count == 1).then(|| val(e, 0)).flatten()), find(0x0117).and_then(|e| val(e, 0))) {
                info.jpegs.push((o as usize, l as usize));
            }
        }
        for e in &es {
            match e.tag {
                0x014A => for i in 0..e.count.min(8) as usize { if let Some(o) = val(e, i) { walk(r, o as usize, info, seen, depth + 1, false); } },
                0x8769 => if let Some(o) = val(e, 0) { walk(r, o as usize, info, seen, depth + 1, false) },
                // Samsung "Type2" maker notes are a plain IFD; LensType is stored inline
                0x927C if info.meta.make.to_uppercase().starts_with("SAMSUNG") => walk(r, e.at, info, seen, depth + 1, false),
                _ => {}
            }
        }
        if !chain { return; }
        off = r.u32(off + 2 + n as usize * 12).unwrap_or(0) as usize;
    }
}

#[cfg(test)]
mod tests {
    /// Build a little-endian TIFF: IFD0 (make, model, orientation 6, Exif IFD), Exif IFD
    /// (focal, makernote IFD with LensType 15), IFD1 with an embedded JPEG.
    #[test]
    fn walks_srw_like_file() {
        let mut b = vec![0u8; 512];
        b[0..2].copy_from_slice(b"II");
        b[2..4].copy_from_slice(&42u16.to_le_bytes());
        b[4..8].copy_from_slice(&8u32.to_le_bytes());
        let put = |b: &mut Vec<u8>, at: usize, entries: &[(u16, u16, u32, u32)], next: u32| {
            b[at..at + 2].copy_from_slice(&(entries.len() as u16).to_le_bytes());
            for (i, (t, ty, c, v)) in entries.iter().enumerate() {
                let e = at + 2 + i * 12;
                b[e..e + 2].copy_from_slice(&t.to_le_bytes());
                b[e + 2..e + 4].copy_from_slice(&ty.to_le_bytes());
                b[e + 4..e + 8].copy_from_slice(&c.to_le_bytes());
                b[e + 8..e + 12].copy_from_slice(&v.to_le_bytes());
            }
            let n = at + 2 + entries.len() * 12;
            b[n..n + 4].copy_from_slice(&next.to_le_bytes());
        };
        b[300..308].copy_from_slice(b"SAMSUNG\0");
        b[310..317].copy_from_slice(b"NX300M\0");
        b[320..324].copy_from_slice(&35u32.to_le_bytes());
        b[324..328].copy_from_slice(&1u32.to_le_bytes());
        put(&mut b, 8, &[(0x010F, 2, 8, 300), (0x0110, 2, 7, 310), (0x0112, 3, 1, 6), (0x8769, 4, 1, 100)], 200);
        put(&mut b, 100, &[(0x920A, 5, 1, 320), (0x927C, 7, 40, 150)], 0);
        put(&mut b, 150, &[(0xA003, 3, 1, 15)], 0);
        put(&mut b, 200, &[(0x0201, 4, 1, 400), (0x0202, 4, 1, 100)], 0);
        b[400] = 0xFF; b[401] = 0xD8;
        let i = super::parse(&b).unwrap();
        assert_eq!(i.meta.make, "SAMSUNG");
        assert_eq!(i.meta.model, "NX300M");
        assert_eq!(i.orientation, 6);
        assert_eq!(i.meta.focal, 35.0);
        assert_eq!(i.meta.lens_type, Some(15));
        assert_eq!(i.jpegs, vec![(400, 100)]);
    }
}
