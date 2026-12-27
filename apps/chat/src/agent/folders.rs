//! Folders the user connects to a project or a chat: which ones may be, and what the model is told about them.
use std::fs::Metadata;
use std::os::windows::fs::MetadataExt;
use std::path::{Component, Path, PathBuf, Prefix};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
use windows::core::w;

use super::rules;

/// The folder as Windows calls it, or why it can't be connected.
pub fn check(p: &Path) -> Result<PathBuf, String> {
    let real = std::fs::canonicalize(p).map_err(|_| "This folder can’t be opened.")?;
    if !real.is_dir() { return Err("This is not a folder.".into()); }
    let Some(Component::Prefix(x)) = real.components().next() else { return Err("This folder can’t be connected.".into()) };
    if !matches!(x.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)) { return Err("Folders in the network can’t be connected.".into()); }
    let real = PathBuf::from(real.to_string_lossy().trim_start_matches(r"\\?\"));
    if real.parent().is_none() { return Err("A whole drive can’t be connected. Pick a folder in it.".into()); }
    let same = |v: &str| std::env::var_os(v).and_then(|v| std::fs::canonicalize(v).ok()).map(|v| PathBuf::from(v.to_string_lossy().trim_start_matches(r"\\?\")));
    for v in ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData", "APPDATA", "LOCALAPPDATA"] {
        // Windows, programs and settings, and folders that hold them
        if same(v).is_some_and(|d| real.starts_with(&d) || d.starts_with(&real)) { return Err("Folders of Windows and of programs, and folders that hold them, can’t be connected. Pick a smaller one.".into()); }
    }
    if real.components().any(|c| matches!(c, Component::Normal(n) if rules::secret(&n.to_string_lossy()))) { return Err("This folder can hold passwords, keys or settings, so it stays closed.".into()); }
    Ok(real)
}

/// Windows' dialog for a folder. Runs on a thread of its own; `Ok(None)`: cancelled.
pub fn pick(owner: isize) -> Result<Option<PathBuf>, String> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let r = (|| -> windows::core::Result<Option<PathBuf>> {
            let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
            let _ = d.SetTitle(w!("Connect a folder"));
            let _ = d.SetOkButtonLabel(w!("Connect"));
            if let Err(e) = d.Show(Some(HWND(owner as _))) { return if e.code() == ERROR_CANCELLED.to_hresult() { Ok(None) } else { Err(e) }; }
            let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let s = p.to_string();
            CoTaskMemFree(Some(p.0 as _));
            Ok(Some(PathBuf::from(s?)))
        })();
        if com.is_ok() { CoUninitialize(); }
        r.map_err(|e| format!("Windows couldn’t give the folder ({:08X}). Please try again.", e.code().0))
    }
}

/// Each with a name of its own for the model, which may not be one of the user's usual folders.
pub fn named(list: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for p in list.iter().filter_map(|p| check(p).ok()) {
        let base = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let taken = |n: &str| ["Desktop", "Documents", "Downloads", "Pictures", "Music", "Videos"].iter().any(|d| d.eq_ignore_ascii_case(n)) || out.iter().any(|o| o.0.eq_ignore_ascii_case(n));
        let name = std::iter::once(base.clone()).chain((2..).map(|i| format!("{base} {i}"))).find(|n| !taken(n)).unwrap_or_default();
        out.push((name, p));
    }
    out
}

/// Folders whose content comes from tools, not from the user.
fn made(name: &str) -> bool { matches!(name.to_lowercase().as_str(), "node_modules" | "target" | "__pycache__" | "venv" | "build" | "dist" | "obj") }
pub fn no_text(p: &Path) -> bool {
    p.extension().is_some_and(|e| ["exe", "dll", "png", "jpg", "jpeg", "gif", "webp", "heic", "mp4", "mov", "mkv", "mp3", "wav", "flac", "zip", "7z", "rar", "pdf", "docx", "xlsx", "pptx", "gguf", "bin", "iso", "ico", "ttf", "psd", "arw", "srw"].contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// Calls `f` for every file, the ones near the top first, until it says false. Secrets are left out, and so are files
/// that are only in the cloud: reading them would download them.
pub fn walk(dir: &Path, f: &mut dyn FnMut(&Path, &Metadata) -> bool) {
    const IN_THE_CLOUD: u32 = 0x0040_0000 | 0x1000;
    if let Ok(m) = std::fs::metadata(dir) && m.is_file() { f(dir, &m); return; }
    let mut queue = std::collections::VecDeque::from([(dir.to_path_buf(), 0)]);
    while let Some((d, deep)) = queue.pop_front() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(m) = e.metadata() else { continue };
            if rules::hidden(&name) || m.is_symlink() { continue; }
            if m.is_dir() { if deep < 16 && !made(&name) { queue.push_back((e.path(), deep + 1)); } }
            else if m.file_attributes() & IN_THE_CLOUD == 0 && !f(&e.path(), &m) { return; }
        }
    }
}

/// What the model is told about a connected folder: its path and what is at its top.
pub fn describe(name: &str, p: &Path) -> String {
    const MAX: usize = 24;
    let mut v: Vec<(bool, String)> = std::fs::read_dir(p).into_iter().flatten().flatten().filter_map(|e| {
        let n = e.file_name().to_string_lossy().into_owned();
        (!rules::hidden(&n) && n.chars().count() <= 60).then(|| (!e.path().is_dir(), n))
    }).collect();
    v.sort_by_key(|x| (x.0, x.1.to_lowercase()));
    let more = v.len().saturating_sub(MAX);
    let l: Vec<String> = v.into_iter().take(MAX).map(|(file, n)| if file { n } else { format!("{n}\\") }).collect();
    format!("{name} ({}): {}{}", p.display(), if l.is_empty() { "empty".into() } else { l.join(", ") }, if more > 0 { format!(" and {more} more") } else { String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole way: Windows' dialog on its own thread, the message to the window, the check. Pick any folder by hand.
    #[test]
    #[ignore = "needs a desktop and someone who picks a folder"]
    fn picked_by_hand() {
        use crate::events::{Ev, Far, WM_QUEUE, pop, post_far};
        use windows::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Owner"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 100, 100, 900, 600, None, None, None, None).unwrap();
            let owner = h.0 as isize;
            std::thread::spawn(move || if let Some(p) = pick(owner).transpose() { post_far(owner, Far::Folder("chat".into(), p)); });
            let mut m = MSG::default();
            while GetMessageW(&mut m, None, 0, 0).as_bool() {
                if m.message == WM_QUEUE { break; }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        let Some(Ev::Folder(_, r)) = pop() else { panic!("nothing arrived") };
        println!("picked {r:?}, connected {:?}", check(&r.clone().unwrap()));
    }

    #[test]
    fn what_may_be_connected() {
        let d = std::env::temp_dir().join(format!("cosmos-folders-{}", std::process::id()));
        for x in ["work", "b\\work", "Documents", ".ssh"] { std::fs::create_dir_all(d.join(x)).unwrap(); }
        // the test's own folder may lie in AppData, which is closed
        if check(&d.join("work")).is_ok() {
            let n = named(&[d.join("work"), d.join("b\\work"), d.join("Documents"), d.join("gone")]);
            assert_eq!(n.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), ["work", "work 2", "Documents 2"]);
        }
        assert!(check(&d.join(".ssh")).is_err());
        for p in ["C:\\", "C:\\Windows", "C:\\Windows\\System32", "C:\\Program Files", "\\\\server\\share", "C:\\users"] { assert!(check(Path::new(p)).is_err(), "{p}"); }
        assert!(check(Path::new(&std::env::var("USERPROFILE").unwrap())).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
