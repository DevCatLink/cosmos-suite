//! Smaller things Windows' Explorer does: shortcuts, the file types under "New", ejecting a drive,
//! starting a program as administrator, the desktop background.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PWSTR};

// ---------------------------------------------------------------- shortcuts

/// "Letter.docx - Shortcut.lnk" in `dir`, or with a number if that is taken.
pub fn shortcut_path(target: &Path, dir: &Path) -> PathBuf {
    let name = match target.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => target.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).collect::<String>() + " drive", // C:\
    };
    crate::fs::unique_name(dir, &format!("{name} - Shortcut.lnk"))
}

/// Make a shortcut to `target` in `dir` (COM must be running on this thread).
pub fn create_shortcut(target: &Path, dir: &Path) -> Result<PathBuf, String> {
    let to = shortcut_path(target, dir);
    let make = || -> windows::core::Result<()> {
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(target.as_os_str()))?;
            if let Some(d) = target.parent().filter(|_| !target.is_dir()) { link.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?; }
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(to.as_os_str()), true)
        }
    };
    make().map(|_| to).map_err(|e| e.message().to_string())
}

// ---------------------------------------------------------------- New

#[derive(Clone, Debug, PartialEq)]
pub enum Content { Empty, Bytes(Vec<u8>), Copy(PathBuf) }

/// A file type that an installed program offers for "New".
#[derive(Clone, Debug)]
pub struct NewType { pub ext: String, pub name: String, pub content: Content }

type NewTypes = Arc<Mutex<Option<Vec<NewType>>>>;

/// The types, read from the registry in the background the first time (None: not ready yet).
pub fn new_types() -> Option<Vec<NewType>> {
    static LIST: OnceLock<NewTypes> = OnceLock::new();
    LIST.get_or_init(|| {
        let slot = NewTypes::default();
        let out = slot.clone();
        let _ = std::thread::Builder::new().name("newtypes".into()).spawn(move || {
            let v = read_new_types();
            *out.lock().unwrap() = Some(v);
            crate::wake();
        });
        slot
    }).lock().unwrap().clone()
}

struct Key(HKEY);
impl Drop for Key { fn drop(&mut self) { unsafe { let _ = RegCloseKey(self.0); } } }

fn open(parent: HKEY, name: &str) -> Option<Key> {
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(parent, &HSTRING::from(name), None, KEY_READ, &mut k).is_ok() }.then_some(Key(k))
}

fn subkeys(k: HKEY) -> Vec<String> {
    let mut out = Vec::new();
    for i in 0.. {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        if unsafe { RegEnumKeyExW(k, i, Some(PWSTR(buf.as_mut_ptr())), &mut len, None, None, None, None) }.is_err() { break; }
        out.push(String::from_utf16_lossy(&buf[..len as usize]));
    }
    out
}

/// A value's kind and bytes (at most 1 MB).
fn value(k: HKEY, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let name = HSTRING::from(name);
    let (mut ty, mut len) = (REG_VALUE_TYPE::default(), 0u32);
    unsafe {
        RegQueryValueExW(k, &name, None, Some(&mut ty), None, Some(&mut len)).ok().ok()?;
        if len > 1 << 20 { return None; }
        let mut b = vec![0u8; len as usize];
        RegQueryValueExW(k, &name, None, Some(&mut ty), Some(b.as_mut_ptr()), Some(&mut len)).ok().ok()?;
        b.truncate(len as usize);
        Some((ty, b))
    }
}

fn text(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    String::from_utf16_lossy(&w)
}

fn read_new_types() -> Vec<NewType> {
    let mut out: Vec<NewType> = Vec::new();
    for ext in subkeys(HKEY_CLASSES_ROOT) {
        // text files have a row of their own; a shortcut needs a wizard
        if !ext.starts_with('.') || matches!(ext.to_lowercase().as_str(), ".txt" | ".lnk" | ".library-ms") { continue; }
        let Some(k) = open(HKEY_CLASSES_ROOT, &ext) else { continue };
        // .ext\ShellNew, or .ext\<program id>\ShellNew as Office writes it
        let own = open(k.0, "ShellNew").and_then(|s| content(&s));
        let content = own.or_else(|| {
            let id = value(k.0, "").map(|v| text(&v.1)).filter(|i| !i.is_empty());
            let mut subs = subkeys(k.0);
            // the program that is in charge of the type first
            subs.sort_by_key(|s| Some(s) != id.as_ref());
            subs.iter().find_map(|s| open(k.0, &format!("{s}\\ShellNew")).and_then(|s| content(&s)))
        });
        let Some(content) = content else { continue };
        out.push(NewType { name: type_name(&ext), ext, content });
    }
    out.sort_by_key(|t| t.name.to_lowercase());
    out.truncate(24);
    out
}

/// What a new file of the type holds. None: only a program could make one.
fn content(k: &Key) -> Option<Content> {
    if let Some((ty, b)) = value(k.0, "Data") { return Some(Content::Bytes(if ty == REG_SZ { text(&b).into_bytes() } else { b })); }
    if let Some((_, b)) = value(k.0, "FileName") {
        let name = crate::ui::chrome::expand(&text(&b), |v| std::env::var(v).ok());
        let p = PathBuf::from(&name);
        let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_default();
        return [p.clone(), win.join("ShellNew").join(&p)].into_iter().find(|f| f.is_absolute() && f.is_file()).map(Content::Copy);
    }
    value(k.0, "NullFile").map(|_| Content::Empty)
}

/// "Microsoft Word Document" for ".docx".
fn type_name(ext: &str) -> String {
    let mut buf = [0u16; 256];
    let mut len = buf.len() as u32;
    let ok = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_FRIENDLYDOCNAME, &HSTRING::from(ext), PCWSTR::null(), Some(PWSTR(buf.as_mut_ptr())), &mut len) }.is_ok();
    let s = if ok { String::from_utf16_lossy(buf.split(|&c| c == 0).next().unwrap_or_default()) } else { String::new() };
    if s.is_empty() { format!("{} file", ext[1..].to_uppercase()) } else { s }
}

/// Make the file. Never replaces one.
pub fn create(path: &Path, c: &Content) -> std::io::Result<()> {
    use std::io::Write;
    let bytes = match c { Content::Empty => Vec::new(), Content::Bytes(b) => b.clone(), Content::Copy(from) => std::fs::read(from)? };
    std::fs::File::create_new(path)?.write_all(&bytes)
}

// ---------------------------------------------------------------- programs, drives, the desktop

/// Start a program as administrator (Windows asks).
pub fn run_as_admin(hwnd: HWND, path: PathBuf) {
    let h = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("runas".into()).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let (file, dir) = (HSTRING::from(path.as_os_str()), HSTRING::from(path.parent().map(|p| p.as_os_str()).unwrap_or_default()));
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, hwnd: HWND(h as _), lpVerb: windows::core::w!("runas"),
            lpFile: PCWSTR(file.as_ptr()), lpDirectory: PCWSTR(dir.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default()
        };
        let _ = ShellExecuteExW(&mut sei);
    });
}

/// Eject a drive, as its menu in Windows does (which says so if something still uses it).
pub fn eject(hwnd: HWND, root: &Path) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu};
    unsafe {
        let Some(cm) = super::item_array(&[root.to_path_buf()]).and_then(|a| a.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject).ok()) else { return false };
        let Ok(menu) = CreatePopupMenu() else { return false };
        let mut ok = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).is_ok();
        if ok {
            let info = CMINVOKECOMMANDINFO { cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd, lpVerb: PCSTR(c"eject".as_ptr() as _), nShow: SW_SHOWNORMAL.0, ..Default::default() };
            ok = cm.InvokeCommand(&info).is_ok();
        }
        let _ = DestroyMenu(menu);
        ok
    }
}

pub fn set_background(path: PathBuf) {
    let _ = std::thread::Builder::new().name("background".into()).spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if let Ok(d) = CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL) { let _ = d.SetWallpaper(PCWSTR::null(), &HSTRING::from(path.as_os_str())); }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_leads_to_its_file() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let dir = std::env::temp_dir().join(format!("galaxy-files-lnk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Brief für Oma.txt");
        std::fs::write(&f, "x").unwrap();
        let a = create_shortcut(&f, &dir).unwrap();
        let b = create_shortcut(&f, &dir).unwrap();
        assert_eq!(a.file_name().unwrap(), "Brief für Oma.txt - Shortcut.lnk");
        assert!(a != b && a.is_file() && b.is_file());
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(a.as_os_str()), STGM_READ).unwrap();
            let mut buf = [0u16; 520];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).unwrap();
            assert!(String::from_utf16_lossy(&buf).trim_end_matches('\0').ends_with("Brief für Oma.txt"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn new_files_never_replace_one() {
        let dir = std::env::temp_dir().join(format!("galaxy-files-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (t, f) = (dir.join("template"), dir.join("a.docx"));
        std::fs::write(&t, "template").unwrap();
        create(&f, &Content::Copy(t)).unwrap();
        assert!(create(&f, &Content::Empty).is_err());
        assert_eq!(std::fs::read(&f).unwrap(), b"template");
        std::fs::remove_dir_all(&dir).unwrap();
        for t in read_new_types() { println!("{} {} {:?}", t.ext, t.name, std::mem::discriminant(&t.content)); }
    }
}
