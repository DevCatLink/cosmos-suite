//! Compiled shaders kept on disk, so only the first start after an update runs the HLSL compiler.
//! Self-contained: other apps can copy this file as it is.
//!
//! One small file per shader, `<entry>.<target>.cso`. It is used only when it was made from exactly
//! the same source and compiler flags and its content is undamaged; everything else is compiled
//! again and replaced. Any disk error just means "not cached".

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAGIC: &[u8; 8] = b"GXCSO\0\0\x01";
/// magic, hash of source + entry + target + flags, hash of the bytecode
const HEADER: usize = 24;

static DIR: OnceLock<PathBuf> = OnceLock::new();

/// Set the folder before the first shader is compiled. Without it nothing is cached.
pub fn init(dir: PathBuf) { let _ = DIR.set(dir); }

/// The bytecode from the cache, or from `compile` (then it is stored for the next start).
pub fn get(src: &str, entry: &str, target: &str, flags: u32, compile: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    let Some(dir) = DIR.get() else { return compile() };
    get_in(dir, src, entry, target, flags, compile)
}

fn get_in(dir: &Path, src: &str, entry: &str, target: &str, flags: u32, compile: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Vec<u8>, String> {
    let key = hash(&[src.as_bytes(), entry.as_bytes(), target.as_bytes(), &flags.to_le_bytes()]);
    let path = dir.join(format!("{entry}.{target}.cso"));
    if let Some(code) = std::fs::read(&path).ok().and_then(|f| unpack(f, key)) { return Ok(code); }
    let code = compile()?;
    store(dir, &path, &pack(&code, key));
    Ok(code)
}

fn pack(code: &[u8], key: u64) -> Vec<u8> {
    [&MAGIC[..], &key.to_le_bytes(), &hash(&[code]).to_le_bytes(), code].concat()
}

fn unpack(mut file: Vec<u8>, key: u64) -> Option<Vec<u8>> {
    if file.len() <= HEADER || file[..8] != MAGIC[..] || file[8..16] != key.to_le_bytes() { return None; }
    if file[16..24] != hash(&[&file[HEADER..]]).to_le_bytes() { return None; }
    file.drain(..HEADER);
    Some(file)
}

/// Temp file + rename: a second window never reads half a file.
fn store(dir: &Path, path: &Path, data: &[u8]) {
    let _ = std::fs::create_dir_all(dir);
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    if std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, path)).is_err() { let _ = std::fs::remove_file(&tmp); }
}

/// FNV-1a over the parts and their lengths (the same on every PC and Rust version).
fn hash(parts: &[&[u8]]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |b: &[u8]| for &x in b { h = (h ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3); };
    for p in parts {
        add(&(p.len() as u64).to_le_bytes());
        add(p);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_only_when_source_matches_and_file_is_intact() {
        let dir = std::env::temp_dir().join(format!("galaxy-cso-test-{}", std::process::id()));
        let get = |src: &str, code: &[u8]| {
            let mut compiled = false;
            let r = get_in(&dir, src, "ps", "ps_5_0", 3, || { compiled = true; Ok(code.to_vec()) }).unwrap();
            (r, compiled)
        };
        assert_eq!(get("a", b"one"), (b"one".to_vec(), true));
        assert_eq!(get("a", b"xxx"), (b"one".to_vec(), false));
        assert_eq!(get("b", b"two"), (b"two".to_vec(), true), "changed source");
        let file = dir.join("ps.ps_5_0.cso");
        let good = std::fs::read(&file).unwrap();
        let mut bad = good.clone();
        *bad.last_mut().unwrap() ^= 1;
        std::fs::write(&file, &bad).unwrap();
        assert_eq!(get("b", b"new"), (b"new".to_vec(), true), "damaged file");
        std::fs::write(&file, &good[..10]).unwrap();
        assert_eq!(get("b", b"two"), (b"two".to_vec(), true), "cut off file");
        assert!(get_in(&dir, "c", "ps", "ps_5_0", 3, || Err("no".into())).is_err());
        assert_eq!(get("b", b"xxx"), (b"two".to_vec(), false), "a failed compile stores nothing");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no temp files left");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
