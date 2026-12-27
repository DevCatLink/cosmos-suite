//! Which of these files are the same? Byte for byte, used by Files ("Find copies") and Gallery ("Copies").
//! Included with `#[path]`; needs the windows crate with Win32_Storage_FileSystem.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

const CHUNK: usize = 256 << 10;

/// Fill `buf` as far as the file goes.
fn fill(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Which files on the disk these really are: two names of one file (hard links) are no copies.
fn identity(f: &File) -> Option<(u32, u64)> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle() as _), &mut i) }.ok()?;
    Some((i.dwVolumeSerialNumber, (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64))
}

/// Split files of one size into groups with the same content (indices into `files`): all are read side
/// by side, and a file leaves its group at the first piece that differs. Files that can't be read, or
/// that no longer have this size, are left out. Empty when cancelled.
pub fn same(files: &[PathBuf], size: u64, cancel: &AtomicBool) -> Vec<Vec<usize>> {
    let mut ids = std::collections::HashSet::new();
    let open: Vec<(File, usize)> = files.iter().enumerate().filter_map(|(i, p)| {
        let f = File::open(p).ok()?;
        if f.metadata().ok()?.len() != size { return None; }
        if let Some(id) = identity(&f) && !ids.insert(id) { return None; }
        Some((f, i))
    }).collect();
    let mut out = Vec::new();
    let mut todo = vec![(open, 0u64)];
    let mut buf = vec![0u8; CHUNK];
    while let Some((group, at)) = todo.pop() {
        if group.len() < 2 { continue; }
        if at >= size { out.push(group.into_iter().map(|o| o.1).collect()); continue; }
        // most different files differ in the first few bytes
        let want = (size - at).min(if at == 0 { 4096 } else { CHUNK as u64 }) as usize;
        let mut parts: Vec<(Vec<u8>, Vec<(File, usize)>)> = Vec::new();
        for mut o in group {
            if cancel.load(Ordering::Relaxed) { return Vec::new(); }
            if fill(&mut o.0, &mut buf[..want]).ok() != Some(want) { continue; }
            match parts.iter_mut().find(|p| p.0 == buf[..want]) {
                Some(p) => p.1.push(o),
                None => parts.push((buf[..want].to_vec(), vec![o])),
            }
        }
        todo.extend(parts.into_iter().map(|p| (p.1, at + want as u64)));
    }
    out
}
