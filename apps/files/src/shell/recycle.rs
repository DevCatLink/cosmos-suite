//! The Recycle Bin, read directly: every drive keeps `X:\$Recycle.Bin\<user SID>\` with a pair of
//! files per deleted item — `$Rxxxxxx.ext` (the item itself) and `$Ixxxxxx.ext` (a small header
//! with the original path, size and deletion time). Reading the `$I` files is much faster than
//! the shell namespace and gives the full original path, which "Restore" and Undo need.

use std::path::{Path, PathBuf};

use crate::fs::{Entry, Extra};

/// One deleted item.
#[derive(Clone, Debug)]
pub struct Item { pub original: PathBuf, pub r_path: PathBuf, pub size: u64, pub deleted: u64, pub is_dir: bool }

/// The current user's SID as text ("S-1-5-21-…").
pub fn user_sid() -> Option<String> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::Security::*;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut tok = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut need = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u8; need as usize];
        let ok = GetTokenInformation(tok, TokenUser, Some(buf.as_mut_ptr() as _), need, &mut need).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(tok);
        if !ok { return None; }
        let tu = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut s = windows::core::PWSTR::null();
        ConvertSidToStringSidW(tu.User.Sid, &mut s).ok()?;
        let r = s.to_string().ok();
        let _ = windows::Win32::Foundation::LocalFree(Some(windows::Win32::Foundation::HLOCAL(s.0 as _)));
        r
    }
}

/// Parse a `$I` file (version 1: Vista–8.1, version 2: Windows 10+).
fn parse_i(b: &[u8]) -> Option<(PathBuf, u64, u64)> {
    if b.len() < 24 { return None; }
    let ver = u64::from_le_bytes(b[0..8].try_into().ok()?);
    let size = u64::from_le_bytes(b[8..16].try_into().ok()?);
    let deleted = u64::from_le_bytes(b[16..24].try_into().ok()?);
    let w: Vec<u16> = match ver {
        2 => {
            let n = u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize;
            b.get(28..28 + n * 2)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
        }
        1 => b.get(24..24 + 520)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
        _ => return None,
    };
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    Some((PathBuf::from(String::from_utf16_lossy(&w[..end])), size, deleted))
}

/// Every deleted item of this user on local drives and SD cards.
pub fn list() -> Vec<Item> {
    let Some(sid) = user_sid() else { return Vec::new() };
    let mut out = Vec::new();
    for d in crate::fs::drives::list() {
        if !matches!(d.kind, crate::fs::drives::DriveKind::Fixed | crate::fs::drives::DriveKind::Removable) { continue; }
        let bin = d.root.join("$Recycle.Bin").join(&sid);
        let Ok(rd) = std::fs::read_dir(&bin) else { continue };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(rest) = name.strip_prefix("$I") else { continue };
            let Ok(bytes) = std::fs::read(e.path()) else { continue };
            let Some((original, size, deleted)) = parse_i(&bytes) else { continue };
            let r_path = bin.join(format!("$R{rest}"));
            let Ok(md) = std::fs::symlink_metadata(&r_path) else { continue };
            out.push(Item { original, r_path, size, deleted, is_dir: md.is_dir() });
        }
    }
    out
}

/// Items as entries for the file view: name = original name, mtime = deletion time,
/// extra = (on-disk `$R` name, original folder). Their directory table is the `$Recycle.Bin` folders.
pub fn entries(items: &[Item]) -> (Vec<PathBuf>, Vec<Entry>) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut out = Vec::with_capacity(items.len());
    for it in items {
        let dir = it.r_path.parent().unwrap_or(Path::new("")).to_path_buf();
        let di = match dirs.iter().position(|d| *d == dir) { Some(i) => i, None => { dirs.push(dir); dirs.len() - 1 } } as u32;
        let name = it.original.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut e = Entry::new(name, if it.is_dir { crate::fs::ATTR_DIR } else { 0x20 }, it.size, it.deleted, di);
        e.extra = Some(Box::new(Extra {
            real: it.r_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            orig: it.original.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        }));
        out.push(e);
    }
    (dirs, out)
}

/// Is this an item in a Recycle Bin, under its on-disk name?
pub fn is_binned(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("$R"))
        && p.ancestors().skip(1).any(|a| a.file_name().is_some_and(|n| n.eq_ignore_ascii_case("$Recycle.Bin")))
}

/// The `$I` file that belongs to a `$R` path (only in a Recycle Bin: other files can be called that too).
pub fn i_of(r_path: &Path) -> Option<PathBuf> {
    if !is_binned(r_path) { return None; }
    let n = r_path.file_name()?.to_string_lossy();
    Some(r_path.with_file_name(format!("$I{}", n.strip_prefix("$R")?)))
}

/// Original path stored for a `$R` item.
pub fn original_of(r_path: &Path) -> Option<PathBuf> {
    parse_i(&std::fs::read(i_of(r_path)?).ok()?).map(|x| x.0)
}

/// Items deleted from these paths, newest deletion first (for Undo of a delete).
pub fn find_deleted(originals: &[PathBuf], since_ft: u64) -> Vec<Item> {
    let mut all: Vec<Item> = list().into_iter()
        .filter(|i| i.deleted + 50_000_000 >= since_ft && originals.iter().any(|o| o.as_os_str().eq_ignore_ascii_case(i.original.as_os_str())))
        .collect();
    all.sort_by_key(|i| std::cmp::Reverse(i.deleted));
    let mut seen: Vec<PathBuf> = Vec::new();
    all.retain(|i| { if seen.contains(&i.original) { false } else { seen.push(i.original.clone()); true } });
    all
}

/// Windows' own "Empty Recycle Bin" (asks for confirmation itself). Can take a while: not for the
/// UI thread. Ok(cancelled?), as in `ops::run`.
pub fn empty(hwnd: windows::Win32::Foundation::HWND) -> Result<bool, String> {
    // it reports "No" and "already empty" as errors that say nothing useful
    Ok(unsafe { windows::Win32::UI::Shell::SHEmptyRecycleBinW(Some(hwnd), windows::core::PCWSTR::null(), 0) }.is_err())
}

/// Number of items and bytes in the bin (for the sidebar badge).
pub fn summary() -> (u64, u64) {
    let mut q = windows::Win32::UI::Shell::SHQUERYRBINFO { cbSize: std::mem::size_of::<windows::Win32::UI::Shell::SHQUERYRBINFO>() as u32, ..Default::default() };
    if unsafe { windows::Win32::UI::Shell::SHQueryRecycleBinW(windows::core::PCWSTR::null(), &mut q) }.is_ok() { (q.i64NumItems as u64, q.i64Size as u64) } else { (0, 0) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_files_only_exist_in_a_bin() {
        assert_eq!(i_of(Path::new(r"C:\$Recycle.Bin\S-1-5-21\$RAB12.txt")), Some(PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21\$IAB12.txt")));
        assert_eq!(i_of(Path::new(r"C:\work\$RAB12.txt")), None);
        assert!(!is_binned(Path::new(r"C:\$Recycle.Bin\S-1-5-21")));
    }
}
