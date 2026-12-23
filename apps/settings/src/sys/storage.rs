//! Storage: drive usage, a fast "biggest folders" scan (FindFirstFileEx with large fetch, on an
//! EcoQoS thread) and cleanup categories with a preview. Nothing is deleted without the user
//! confirming the preview, and only inside the fixed cache/temp locations listed here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::Storage::FileSystem::*;
use windows::core::HSTRING;

#[derive(Clone, Debug)]
pub struct Drive { pub root: String, pub label: String, pub total: u64, pub free: u64, pub removable: bool }

pub fn drives() -> Vec<Drive> {
    let mut out = vec![];
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 { continue; }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let h = HSTRING::from(root.as_str());
        let ty = unsafe { GetDriveTypeW(&h) };
        if ty != 3 /* DRIVE_FIXED */ && ty != 2 /* DRIVE_REMOVABLE */ { continue; }
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(&h, None, Some(&mut total), Some(&mut free)) }.is_err() { continue; }
        let mut name = [0u16; 128];
        unsafe { let _ = GetVolumeInformationW(&h, Some(&mut name), None, None, None, None); }
        let n = name.iter().position(|&c| c == 0).unwrap_or(0);
        out.push(Drive { label: String::from_utf16_lossy(&name[..n]), root, total, free, removable: ty == 2 });
    }
    out
}

// ---- biggest folders

pub struct Node { pub name: Box<str>, pub parent: u32, pub size: u64, pub children: Vec<u32> }

#[derive(Default)]
pub struct Progress { pub files: AtomicU64, pub bytes: AtomicU64, pub skipped: AtomicU64 }

pub struct Scan {
    pub root: PathBuf,
    pub progress: Arc<Progress>,
    cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Vec<Node>>>>,
    pub started: std::time::Instant,
    /// Folder shown (node id) and how long the scan took.
    pub view: u32,
    pub took: Option<f32>,
}

impl Scan {
    pub fn start(root: PathBuf, ctx: egui::Context) -> Self {
        let progress = Arc::new(Progress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        let result = Arc::new(Mutex::new(None));
        let (p, c, r, rt) = (progress.clone(), cancel.clone(), result.clone(), root.clone());
        crate::power::spawn("scan", move || {
            let nodes = scan(&rt, &p, &c);
            if !c.load(Ordering::Relaxed) { *r.lock().unwrap() = Some(nodes); }
            ctx.request_repaint();
        });
        Scan { root, progress, cancel, result, started: std::time::Instant::now(), view: 0, took: None }
    }
}

impl Drop for Scan { fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); } }

/// Directory tree with sizes. Junctions/symlinks are not followed (no loops, no double counting).
fn scan(root: &Path, p: &Progress, cancel: &AtomicBool) -> Vec<Node> {
    let mut nodes = vec![Node { name: root.display().to_string().into(), parent: u32::MAX, size: 0, children: vec![] }];
    let mut stack: Vec<(u32, PathBuf)> = vec![(0, root.to_path_buf())];
    while let Some((id, dir)) = stack.pop() {
        if cancel.load(Ordering::Relaxed) { break; }
        let pat = HSTRING::from(dir.join("*").as_os_str());
        let mut fd = WIN32_FIND_DATAW::default();
        let h = unsafe { FindFirstFileExW(&pat, FindExInfoBasic, &mut fd as *mut _ as _, FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH) };
        let Ok(h) = h else { p.skipped.fetch_add(1, Ordering::Relaxed); continue };
        let mut own = 0u64;
        loop {
            let n = fd.cFileName.iter().position(|&c| c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&fd.cFileName[..n]);
            let attr = fd.dwFileAttributes;
            if name != "." && name != ".." {
                if attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                    if attr & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 {
                        let child = nodes.len() as u32;
                        nodes.push(Node { name: name.as_str().into(), parent: id, size: 0, children: vec![] });
                        nodes[id as usize].children.push(child);
                        stack.push((child, dir.join(&name)));
                    }
                } else {
                    let sz = (fd.nFileSizeHigh as u64) << 32 | fd.nFileSizeLow as u64;
                    own += sz;
                    p.files.fetch_add(1, Ordering::Relaxed);
                    p.bytes.fetch_add(sz, Ordering::Relaxed);
                }
            }
            if unsafe { FindNextFileW(h, &mut fd) }.is_err() { break; }
        }
        unsafe { let _ = FindClose(h); }
        nodes[id as usize].size += own;
    }
    // children always come after their parent: add sizes bottom-up
    for i in (1..nodes.len()).rev() {
        let (s, par) = (nodes[i].size, nodes[i].parent as usize);
        nodes[par].size += s;
    }
    for i in 0..nodes.len() {
        let mut ch = std::mem::take(&mut nodes[i].children);
        ch.sort_by(|a, b| nodes[*b as usize].size.cmp(&nodes[*a as usize].size));
        nodes[i].children = ch;
    }
    nodes
}

pub fn node_path(nodes: &[Node], mut id: u32) -> PathBuf {
    let mut parts = vec![];
    while id != u32::MAX { parts.push(nodes[id as usize].name.to_string()); id = nodes[id as usize].parent; }
    parts.reverse();
    let mut p = PathBuf::from(&parts[0]);
    for x in &parts[1..] { p.push(x); }
    p
}

// ---- cleanup

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Junk { Temp, Thumbnails, Galaxy, RecycleBin }

impl Junk {
    pub const ALL: [Junk; 4] = [Junk::Temp, Junk::Thumbnails, Junk::Galaxy, Junk::RecycleBin];
    pub fn name(self) -> &'static str {
        match self { Junk::Temp => "Temporary files", Junk::Thumbnails => "Thumbnail cache", Junk::Galaxy => "Cosmos Suite caches", Junk::RecycleBin => "Recycle Bin" }
    }
    pub fn help(self) -> &'static str {
        match self {
            Junk::Temp => "Your temp folder (files older than a day; files in use are skipped).",
            Junk::Thumbnails => "Explorer's thumbnail database; Windows rebuilds it as you browse.",
            Junk::Galaxy => "Thumbnails, proxies and caches of the Cosmos apps; rebuilt when needed.",
            Junk::RecycleBin => "Files you deleted. Emptying it can't be undone.",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Found { pub files: Vec<(PathBuf, u64)>, pub total: u64 }

fn walk(dir: &Path, older_than: Option<std::time::Duration>, out: &mut Found) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() { continue; }
        if ft.is_dir() { walk(&e.path(), older_than, out); continue; }
        let Ok(md) = e.metadata() else { continue };
        if let Some(age) = older_than {
            if md.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a < age) { continue; }
        }
        out.total += md.len();
        out.files.push((e.path(), md.len()));
    }
}

/// Cosmos app cache folders: %LOCALAPPDATA%\GalaxyStudio\<App>\{cache,thumbs,proxies}.
pub fn galaxy_caches() -> Vec<PathBuf> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(super::shell::suite_dir()) else { return v };
    for app in rd.flatten().filter(|e| e.path().is_dir()) {
        for n in ["cache", "thumbs", "proxies"] {
            let p = app.path().join(n);
            if p.is_dir() && !v.iter().any(|q: &PathBuf| q.as_os_str().eq_ignore_ascii_case(p.as_os_str())) { v.push(p); }
        }
    }
    v
}

fn recycle_items() -> Found {
    let mut f = Found::default();
    let Some(sid) = user_sid() else { return f };
    for d in drives() {
        let dir = PathBuf::from(&d.root).join("$Recycle.Bin").join(&sid);
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            // $I<id> holds the original path and size of $R<id> (v2: length-prefixed path at 28)
            if !e.file_name().to_string_lossy().starts_with("$I") { continue; }
            let Ok(b) = std::fs::read(e.path()) else { continue };
            if b.len() < 28 { continue; }
            let size = u64::from_le_bytes(b[8..16].try_into().unwrap());
            let start = if b[0] == 2 { 28 } else { 24 };
            let name: Vec<u16> = b[start..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
            f.total += size;
            f.files.push((PathBuf::from(String::from_utf16_lossy(&name)), size));
        }
    }
    f
}

fn user_sid() -> Option<String> {
    use windows::Win32::Security::*;
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::Win32::System::Threading::*;
    unsafe {
        let mut tok = windows::Win32::Foundation::HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok).ok()?;
        let mut need = 0u32;
        let _ = GetTokenInformation(tok, TokenUser, None, 0, &mut need);
        let mut buf = vec![0u64; need as usize / 8 + 1];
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

/// Find what each category would remove (blocking; run on a worker).
pub fn find(j: Junk) -> Found {
    let mut f = Found::default();
    match j {
        Junk::Temp => walk(&std::env::temp_dir(), Some(std::time::Duration::from_secs(86400)), &mut f),
        Junk::Thumbnails => {
            let d = super::shell::local_appdata().join(r"Microsoft\Windows\Explorer");
            if let Ok(rd) = std::fs::read_dir(&d) {
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_lowercase();
                    if n.starts_with("thumbcache_") && n.ends_with(".db") {
                        let l = e.metadata().map(|m| m.len()).unwrap_or(0);
                        f.total += l; f.files.push((e.path(), l));
                    }
                }
            }
        }
        Junk::Galaxy => for d in galaxy_caches() { walk(&d, None, &mut f) },
        Junk::RecycleBin => f = recycle_items(),
    }
    f.files.sort_by_key(|x| std::cmp::Reverse(x.1));
    f
}

/// Delete exactly the previewed files (or empty the Recycle Bin). Returns (bytes freed, files skipped).
pub fn clean(j: Junk, found: &Found) -> (u64, usize) {
    if j == Junk::RecycleBin {
        use windows::Win32::UI::Shell::*;
        let r = unsafe { SHEmptyRecycleBinW(None, windows::core::PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) };
        return if r.is_ok() { (found.total, 0) } else { (0, found.files.len()) };
    }
    let roots: Vec<PathBuf> = match j {
        Junk::Temp => vec![std::env::temp_dir()],
        Junk::Thumbnails => vec![super::shell::local_appdata().join(r"Microsoft\Windows\Explorer")],
        Junk::Galaxy => galaxy_caches(),
        Junk::RecycleBin => unreachable!(),
    };
    let (mut freed, mut skipped) = (0, 0);
    for (p, sz) in &found.files {
        // safety net: only ever inside the category's own folders
        if !roots.iter().any(|r| p.starts_with(r)) { skipped += 1; continue; }
        if std::fs::remove_file(p).is_ok() { freed += sz; } else { skipped += 1; }
    }
    // cache folders left empty (never the roots themselves; temp folders are left alone: apps expect them)
    if j == Junk::Cosmos { for r in &roots { remove_empty(r, true); } }
    (freed, skipped)
}

fn remove_empty(dir: &Path, root: bool) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        if e.file_type().map(|t| t.is_dir() && !t.is_symlink()).unwrap_or(false) { remove_empty(&e.path(), false); }
    }
    if !root { let _ = std::fs::remove_dir(dir); }
}
