//! The apps inside this exe. `tools/pack.py` writes `payload/index.json` (what is in it) and
//! `payload/payload.bin`: one xz stream per app (or extra), each of which unpacks to a list of
//! `[u16 LE name length][name, UTF-8, '/'-separated][u64 LE size][bytes]`.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Deserialize;

static INDEX: &str = include_str!("../payload/index.json");
static DATA: &[u8] = include_bytes!("../payload/payload.bin");

#[derive(Deserialize, Clone, Debug)]
pub struct Entry {
    /// App id ("Video") or extra id ("index-int8cal").
    pub id: String,
    #[serde(default)]
    pub version: String,
    pub offset: u64,
    /// Packed and unpacked size in bytes.
    pub clen: u64,
    pub ulen: u64,
}

#[derive(Deserialize, Default)]
struct Index { apps: Vec<Entry>, extras: Vec<Entry> }

fn index() -> &'static Index {
    static I: std::sync::OnceLock<Index> = std::sync::OnceLock::new();
    I.get_or_init(|| serde_json::from_str(INDEX).unwrap_or_default())
}

pub fn app(id: &str) -> Option<&'static Entry> { index().apps.iter().find(|e| e.id == id) }
pub fn extra(id: &str) -> Option<&'static Entry> { index().extras.iter().find(|e| e.id == id) }

/// Counts what has been unpacked, for the progress bar.
struct Counting<'a, F: FnMut(u64)> { out: &'a mut Vec<u8>, tick: F, since: u64 }
impl<F: FnMut(u64)> std::io::Write for Counting<'_, F> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.out.extend_from_slice(b);
        self.since += b.len() as u64;
        if self.since >= 1 << 20 { (self.tick)(self.since); self.since = 0; }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

/// A plain relative path inside the package (no `..`, no drive, no leading slash).
fn safe(rel: &str) -> bool {
    !rel.is_empty() && !rel.starts_with('/') && !rel.contains('\\') && !rel.contains(':')
        && rel.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// Unpack `e` into `dest`. Every file is written next to its final name first and then renamed
/// over it, so a failure never leaves a half-written exe. `progress(bytes)` gets unpacked bytes.
pub fn unpack(e: &Entry, dest: &Path, mut progress: impl FnMut(u64)) -> Result<Vec<PathBuf>, String> {
    let end = e.offset.checked_add(e.clen).filter(|&x| x as usize <= DATA.len()).ok_or("the setup file is damaged (payload too short); download it again")?;
    let packed = &DATA[e.offset as usize..end as usize];
    let mut buf = Vec::with_capacity(e.ulen as usize);
    {
        let mut w = Counting { out: &mut buf, tick: &mut progress, since: 0 };
        lzma_rs::xz_decompress(&mut std::io::BufReader::new(packed), &mut w).map_err(|x| format!("the setup file is damaged ({x:?}); download it again"))?;
        let rest = w.since;
        (w.tick)(rest);
    }
    let mut r = &buf[..];
    let mut files = vec![];
    std::fs::create_dir_all(dest).map_err(|x| format!("{}: {x}", dest.display()))?;
    while !r.is_empty() {
        let mut n2 = [0u8; 2];
        r.read_exact(&mut n2).map_err(|_| "damaged package")?;
        let mut name = vec![0u8; u16::from_le_bytes(n2) as usize];
        r.read_exact(&mut name).map_err(|_| "damaged package")?;
        let name = String::from_utf8(name).map_err(|_| "damaged package")?;
        let mut n8 = [0u8; 8];
        r.read_exact(&mut n8).map_err(|_| "damaged package")?;
        let size = u64::from_le_bytes(n8) as usize;
        if !safe(&name) || size > r.len() { return Err("damaged package".into()); }
        let (data, rest) = r.split_at(size);
        r = rest;
        let path = dest.join(name.replace('/', "\\"));
        if let Some(d) = path.parent() { std::fs::create_dir_all(d).map_err(|x| format!("{}: {x}", d.display()))?; }
        let tmp = PathBuf::from(format!("{}.setup-new", path.display()));
        std::fs::write(&tmp, data).map_err(|x| format!("{}: {x}", tmp.display()))?;
        // a file that's still open (an app we couldn't close) fails here, with its name
        let mut tries = 0;
        while let Err(x) = std::fs::rename(&tmp, &path) {
            tries += 1;
            if tries > 20 { let _ = std::fs::remove_file(&tmp); return Err(format!("{} is in use ({x}). Close it and try again.", path.display())); }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        files.push(path);
    }
    Ok(files)
}
