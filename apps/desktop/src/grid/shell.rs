//! The desktop's items and the shell operations on them, all through the real shell namespace:
//! the Desktop root folder merges the user's Desktop, the Public Desktop and namespace items
//! (This PC, Recycle Bin, …) exactly like Explorer's desktop. Open, rename, delete (to the Recycle
//! Bin, with Undo) and the right-click menu are the shell's own (IContextMenu / IFileOperation),
//! so shell extensions and Windows' confirmation dialogs work as usual.

use std::cell::RefCell;
use std::path::PathBuf;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::SystemServices::{SFGAO_CANRENAME, SFGAO_FILESYSTEM, SFGAO_FOLDER, SFGAO_STREAM};
use windows::Win32::UI::Shell::Common::{ITEMIDLIST, STRRET};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PSTR, PWSTR};

/// One desktop item. `pidl` is its absolute ID list (the desktop is the namespace root, so the
/// child ID list of the Desktop folder is absolute too).
#[derive(Clone, Debug)]
pub struct Item {
    /// Stable identity: the parsing name, lower-case ("c:\users\…\desktop\a.txt", "::{20d04fe0-…}").
    pub key: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub pidl: Vec<u8>,
    pub folder: bool,
    pub can_rename: bool,
}

thread_local! {
    static DESKTOP: Option<IShellFolder> = unsafe { SHGetDesktopFolder().ok() };
    /// The context menu being shown (owner-drawn submenus are drawn by it).
    static MENU: RefCell<Option<(Option<IContextMenu2>, Option<IContextMenu3>)>> = const { RefCell::new(None) };
}

pub fn desktop() -> Option<IShellFolder> { DESKTOP.with(|d| d.clone()) }

fn strret(sf: &IShellFolder, pidl: *const ITEMIDLIST, flags: SHGDNF) -> Option<String> {
    unsafe {
        let mut sr = STRRET::default();
        sf.GetDisplayNameOf(pidl, flags, &mut sr).ok()?;
        let mut p = PWSTR::null();
        StrRetToStrW(&mut sr, Some(pidl), &mut p).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

pub fn pidl_ptr(b: &[u8]) -> *const ITEMIDLIST { b.as_ptr() as *const ITEMIDLIST }

/// System icons Explorer can show on the desktop ("Desktop icon settings"): CLSID and whether it is
/// shown when the user never changed the setting.
const SYSTEM_ICONS: [(&str, bool); 5] = [
    ("{645ff040-5081-101b-9f08-00aa002f954e}", true),  // Recycle Bin
    ("{20d04fe0-3aea-1069-a2d8-08002b30309d}", false), // This PC
    ("{59031a47-3f72-44a7-89c5-5595fe6b30ee}", false), // the user's files folder
    ("{f02c1a0d-be21-4350-88b0-7367fc96ef3c}", false), // Network
    ("{5399e694-6ce5-4d6c-8fce-1d8870fdcba0}", false), // Control Panel
];

/// Which system icons are switched on (HKCU\...\HideDesktopIcons\NewStartPanel: 0 = shown).
fn enabled_system_icons() -> Vec<&'static str> {
    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\HideDesktopIcons\NewStartPanel";
    SYSTEM_ICONS.iter().filter(|(clsid, default_on)| {
        let upper = clsid.to_uppercase();
        match crate::util::reg_get_dword(KEY, clsid).or_else(|| crate::util::reg_get_dword(KEY, &upper)) {
            Some(v) => v == 0,
            None => *default_on,
        }
    }).map(|c| c.0).collect()
}

/// List the desktop exactly like Explorer's: the files of the user's Desktop and the Public
/// Desktop (merged by the shell's Desktop root; hidden and system files such as desktop.ini left
/// out) plus the system icons enabled in "Desktop icon settings". The root also lists namespace
/// items (Home, Gallery, Libraries, drives, phones…) that Explorer's desktop does not show; those
/// are filtered out. Each item appears once (by parsing name).
pub fn enumerate(hwnd: HWND) -> Vec<Item> {
    let dirs: Vec<String> = [desktop_path(), known_path(&FOLDERID_PublicDesktop)].into_iter().flatten()
        .map(|p| p.to_string_lossy().trim_end_matches('\\').to_lowercase()).collect();
    let system = enabled_system_icons();
    let profile = std::env::var("USERPROFILE").unwrap_or_default().to_lowercase();
    let mut seen = std::collections::HashSet::new();
    root_items(hwnd).into_iter().filter(|it| {
        let keep = match &it.path {
            Some(p) => {
                let parent = p.parent().map(|d| d.to_string_lossy().trim_end_matches('\\').to_lowercase()).unwrap_or_default();
                let on_desktop = dirs.contains(&parent) && !hidden_or_system(p);
                // the user's files folder is a system icon that has a path
                let user_files = system.contains(&SYSTEM_ICONS[2].0) && !profile.is_empty() && p.to_string_lossy().to_lowercase() == profile;
                on_desktop || user_files
            }
            None => system.iter().any(|c| it.key == format!("::{c}")),
        };
        keep && seen.insert(it.key.clone())
    }).collect()
}

fn hidden_or_system(p: &std::path::Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    std::fs::symlink_metadata(p).map(|m| m.file_attributes() & 0x6 != 0).unwrap_or(true)
}

/// The folders whose files make up the desktop: the user's and the public one.
pub fn desktop_folders() -> Vec<PathBuf> { [desktop_path(), known_path(&FOLDERID_PublicDesktop)].into_iter().flatten().collect() }

fn known_path(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}

/// Every child of the shell's Desktop root.
fn root_items(hwnd: HWND) -> Vec<Item> {
    let Some(sf) = desktop() else { return Vec::new() };
    let mut out = Vec::new();
    unsafe {
        let mut en = None;
        let flags = (SHCONTF_FOLDERS.0 | SHCONTF_NONFOLDERS.0) as u32;
        if sf.EnumObjects(hwnd, flags, &mut en).is_err() { return out; }
        let Some(en) = en else { return out };
        loop {
            let mut arr = [std::ptr::null_mut::<ITEMIDLIST>(); 1];
            let mut n = 0u32;
            if en.Next(&mut arr, Some(&mut n)).0 != 0 || n == 0 { break; }
            let pidl = arr[0];
            let size = ILGetSize(Some(pidl)) as usize;
            let bytes = std::slice::from_raw_parts(pidl as *const u8, size).to_vec();
            let mut attrs = SFGAO_FOLDER.0 | SFGAO_CANRENAME.0 | SFGAO_FILESYSTEM.0 | SFGAO_STREAM.0;
            let _ = sf.GetAttributesOf(&[pidl as *const _], &mut attrs);
            let name = strret(&sf, pidl, SHGDN_NORMAL).unwrap_or_default();
            let parsing = strret(&sf, pidl, SHGDN_FORPARSING).unwrap_or_else(|| name.clone());
            let mut buf = [0u16; 260];
            let path = SHGetPathFromIDListW(pidl, &mut buf).as_bool().then(|| PathBuf::from(crate::util::from_wide(&buf)));
            // zip files are "folders" with a stream: treat them as files
            let folder = attrs & SFGAO_FOLDER.0 != 0 && attrs & SFGAO_STREAM.0 == 0;
            out.push(Item { key: parsing.to_lowercase(), name, path, pidl: bytes, folder, can_rename: attrs & SFGAO_CANRENAME.0 != 0 });
            CoTaskMemFree(Some(pidl as _));
        }
    }
    out
}

/// Open with the default verb. Folders go to Cosmos Files when it is installed.
pub fn open(hwnd: HWND, it: &Item) {
    if it.folder && let Some(p) = &it.path && p.is_dir() && crate::util::run_sibling("GalaxyFiles", &crate::util::quote(&p.to_string_lossy())) {
        return;
    }
    unsafe {
        let mut sei = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_ASYNCOK,
            hwnd,
            lpIDList: pidl_ptr(&it.pidl) as _,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut sei);
    }
}

fn shell_item(it: &Item) -> Option<IShellItem> { unsafe { SHCreateItemFromIDList(pidl_ptr(&it.pidl)).ok() } }

fn item_array(items: &[&Item]) -> Option<IShellItemArray> {
    let ptrs: Vec<*const ITEMIDLIST> = items.iter().map(|i| pidl_ptr(&i.pidl)).collect();
    unsafe { SHCreateShellItemArrayFromIDLists(&ptrs).ok() }
}

fn file_op(hwnd: HWND) -> Option<IFileOperation> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL).ok()?;
        let _ = op.SetOwnerWindow(hwnd);
        Some(op)
    }
}

/// The file name for a new name typed over the shown one. Windows hides the ending of shortcuts
/// (and of every known type, if set so), and IFileOperation takes the name as it is: without its
/// ".lnk" a shortcut would be broken.
fn full_name(path: Option<&std::path::Path>, shown: &str, new: &str) -> String {
    let Some(ext) = path.and_then(|p| p.extension()).map(|e| format!(".{}", e.to_string_lossy())) else { return new.to_string() };
    let ends = |s: &str| s.to_lowercase().ends_with(&ext.to_lowercase());
    if ends(shown) || ends(new) { new.to_string() } else { format!("{new}{ext}") }
}

/// Rename through the shell (Undo-able, Windows handles conflicts).
pub fn rename(hwnd: HWND, it: &Item, new_name: &str) -> bool {
    let (Some(op), Some(si)) = (file_op(hwnd), shell_item(it)) else { return false };
    let new_name = full_name(it.path.as_deref().filter(|p| p.is_file()), &it.name, new_name);
    unsafe {
        let _ = op.SetOperationFlags(FOF_ALLOWUNDO);
        op.RenameItem(&si, &HSTRING::from(new_name), None).is_ok() && op.PerformOperations().is_ok()
    }
}

/// Delete to the Recycle Bin. Windows asks if the user wants that, and always when the bin can't take it
/// (too big, a network folder), because then it is for good.
pub fn recycle(hwnd: HWND, items: &[&Item]) {
    let (Some(op), Some(arr)) = (file_op(hwnd), item_array(items)) else { return };
    unsafe {
        let _ = op.SetOperationFlags(FILEOPERATION_FLAGS(FOF_ALLOWUNDO.0 | FOFX_RECYCLEONDELETE.0 | FOF_WANTNUKEWARNING.0));
        if op.DeleteItems(&arr).is_ok() { let _ = op.PerformOperations(); }
    }
}

/// The shell data object for these items (drag out, copy/cut).
pub fn data_object(hwnd: HWND, items: &[&Item]) -> Option<windows::Win32::System::Com::IDataObject> {
    let sf = desktop()?;
    let ptrs: Vec<*const ITEMIDLIST> = items.iter().map(|i| pidl_ptr(&i.pidl)).collect();
    unsafe { sf.GetUIObjectOf(hwnd, &ptrs, None).ok() }
}

/// Ctrl+C / Ctrl+X: put the items on the clipboard the way Explorer does.
pub fn clipboard(hwnd: HWND, items: &[&Item], cut: bool) {
    let Some(d) = data_object(hwnd, items) else { return };
    unsafe {
        if cut {
            // "Preferred DropEffect" = MOVE tells the paste target to move
            let cf = RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect"));
            if let Ok(g) = windows::Win32::System::Memory::GlobalAlloc(windows::Win32::System::Memory::GMEM_MOVEABLE, 4) {
                let p = windows::Win32::System::Memory::GlobalLock(g) as *mut u32;
                if !p.is_null() { *p = 2; let _ = windows::Win32::System::Memory::GlobalUnlock(g); }
                let fmt = FORMATETC { cfFormat: cf as u16, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
                let med = STGMEDIUM { tymed: TYMED_HGLOBAL.0 as u32, u: STGMEDIUM_0 { hGlobal: g }, pUnkForRelease: std::mem::ManuallyDrop::new(None) };
                let _ = d.SetData(&fmt, &med, true);
            }
        }
        let _ = windows::Win32::System::Ole::OleSetClipboard(&d);
    }
}

/// Show the shell's menu for `items` (or the desktop background menu when empty) at screen point
/// `pt`. True when "Rename" was picked: that happens in our grid.
pub fn context_menu(hwnd: HWND, items: &[&Item], pt: POINT) -> bool {
    let Some(sf) = desktop() else { return false };
    unsafe {
        let cm: Option<IContextMenu> = if items.is_empty() {
            // background menu of the user's Desktop folder (New, Paste, Display settings, Personalize)
            SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()
                .and_then(|i| i.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject).ok())
                .and_then(|f| f.CreateViewObject::<IContextMenu>(hwnd).ok())
        } else {
            let ptrs: Vec<*const ITEMIDLIST> = items.iter().map(|i| pidl_ptr(&i.pidl)).collect();
            sf.GetUIObjectOf(hwnd, &ptrs, None).ok()
        };
        let Some(cm) = cm else { return false };
        let Ok(menu) = CreatePopupMenu() else { return false };
        let mut flags = CMF_NORMAL | CMF_CANRENAME;
        if windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0 { flags |= CMF_EXTENDEDVERBS; }
        let _ = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, flags);
        MENU.with(|m| *m.borrow_mut() = Some((cm.cast().ok(), cm.cast().ok())));
        let _ = SetForegroundWindow(hwnd); // so the menu closes when clicking elsewhere
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
        MENU.with(|m| *m.borrow_mut() = None);
        let mut rename = false;
        if cmd > 0 {
            let id = (cmd - 1) as usize;
            let mut verb = [0u8; 64];
            let v = if cm.GetCommandString(id, GCS_VERBA, None, PSTR(verb.as_mut_ptr()), verb.len() as u32).is_ok() {
                String::from_utf8_lossy(&verb[..verb.iter().position(|&c| c == 0).unwrap_or(0)]).to_ascii_lowercase()
            } else { String::new() };
            if v == "rename" { rename = true; } else {
                let dir = HSTRING::from(desktop_path().map(|p| p.into_os_string()).unwrap_or_default());
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: 0x4000 /* CMIC_MASK_UNICODE */ | CMIC_MASK_PTINVOKE | 0x0010_0000 /* CMIC_MASK_ASYNCOK */,
                    hwnd,
                    lpVerb: PCSTR(id as *const u8),
                    lpVerbW: PCWSTR(id as *const u16),
                    lpDirectoryW: PCWSTR(dir.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: pt,
                    ..Default::default()
                };
                let _ = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
            }
        }
        let _ = DestroyMenu(menu);
        rename
    }
}

/// Invoke a verb ("paste", …) of the desktop background menu.
pub fn background_verb(hwnd: HWND, verb: &str) {
    unsafe {
        let Some(cm) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()
            .and_then(|i| i.BindToHandler::<_, IShellFolder>(None, &BHID_SFObject).ok())
            .and_then(|f| f.CreateViewObject::<IContextMenu>(hwnd).ok()) else { return };
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
        let v = std::ffi::CString::new(verb).unwrap_or_default();
        let info = CMINVOKECOMMANDINFO { cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd, lpVerb: PCSTR(v.as_ptr() as _), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let _ = cm.InvokeCommand(&info);
        let _ = DestroyMenu(menu);
    }
}

/// Window procedure hook while a shell menu is open: owner-drawn submenus ("Send to", "Open with")
/// are drawn by the extension. Returns Some when the menu handled the message.
pub fn menu_message(msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR) { return None; }
    MENU.with(|m| {
        let m = m.try_borrow().ok()?;
        let (cm2, cm3) = m.as_ref()?;
        let mut r = LRESULT(0);
        unsafe {
            if let Some(c) = cm3 && c.HandleMenuMsg2(msg, w, l, Some(&mut r)).is_ok() { return Some(r); }
            if let Some(c) = cm2 && c.HandleMenuMsg(msg, w, l).is_ok() { return Some(LRESULT(0)); }
        }
        None
    })
}

pub fn desktop_path() -> Option<PathBuf> { known_path(&FOLDERID_Desktop) }

/// Watch the user's and the public Desktop folders; changes arrive as `msg` on `hwnd`.
pub fn watch(hwnd: HWND, msg: u32) -> u32 {
    unsafe {
        let mut entries = Vec::new();
        let mut owned = Vec::new();
        for id in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop] {
            if let Ok(p) = SHGetKnownFolderIDList(id, 0, None) { owned.push(p); entries.push(SHChangeNotifyEntry { pidl: p, fRecursive: false.into() }); }
        }
        let events = SHCNE_CREATE.0 | SHCNE_DELETE.0 | SHCNE_MKDIR.0 | SHCNE_RMDIR.0 | SHCNE_RENAMEITEM.0 | SHCNE_RENAMEFOLDER.0
            | SHCNE_UPDATEDIR.0 | SHCNE_UPDATEITEM.0 | SHCNE_ATTRIBUTES.0 | SHCNE_UPDATEIMAGE.0;
        let id = SHChangeNotifyRegister(hwnd, SHCNRF_ShellLevel | SHCNRF_InterruptLevel, events as i32, msg, entries.len() as i32, entries.as_ptr());
        for p in owned { CoTaskMemFree(Some(p as _)); }
        id
    }
}

pub fn unwatch(id: u32) { if id != 0 { unsafe { let _ = SHChangeNotifyDeregister(id); } } }

/// The shell drop target for dropping onto `it` (a folder, the Recycle Bin, an app) or, with
/// None, into the Desktop folder itself.
pub fn drop_target(hwnd: HWND, it: Option<&Item>) -> Option<windows::Win32::System::Ole::IDropTarget> {
    unsafe {
        match it {
            Some(it) => desktop()?.GetUIObjectOf(hwnd, &[pidl_ptr(&it.pidl)], None).ok(),
            None => {
                let folder: IShellFolder = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?
                    .BindToHandler(None, &BHID_SFObject).ok()?;
                folder.CreateViewObject(hwnd).ok()
            }
        }
    }
}

/// The apps Windows recommends for opening this file ("Open with ▸"), as (name, handler).
pub fn open_with(path: &std::path::Path) -> Vec<(String, IAssocHandler)> {
    let Some(ext) = path.extension().map(|e| format!(".{}", e.to_string_lossy())) else { return Vec::new() };
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = SHAssocEnumHandlers(&HSTRING::from(ext), ASSOC_FILTER_RECOMMENDED) else { return out };
        loop {
            let mut one = [None];
            let mut n = 0u32;
            if en.Next(&mut one, Some(&mut n)).is_err() || n == 0 { break; }
            let Some(h) = one[0].take() else { break };
            if let Ok(p) = h.GetUIName() {
                let name = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as _));
                if !name.is_empty() { out.push((name, h)); }
            }
            if out.len() >= 8 { break; }
        }
    }
    out
}

/// Open the items with one of the `open_with` handlers.
pub fn open_with_handler(hwnd: HWND, h: &IAssocHandler, items: &[&Item]) {
    if let Some(d) = data_object(hwnd, items) { unsafe { let _ = h.Invoke(&d); } }
}

/// Run a shell verb ("properties", "openas", …) on the items, as the real menu would.
pub fn invoke_verb(hwnd: HWND, items: &[&Item], verb: &str) {
    let Some(sf) = desktop() else { return };
    let ptrs: Vec<*const ITEMIDLIST> = items.iter().map(|i| pidl_ptr(&i.pidl)).collect();
    unsafe {
        let Ok(cm) = sf.GetUIObjectOf::<IContextMenu>(hwnd, &ptrs, None) else { return };
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
        let v = std::ffi::CString::new(verb).unwrap_or_default();
        let info = CMINVOKECOMMANDINFO { cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32, hwnd, lpVerb: PCSTR(v.as_ptr() as _), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        let _ = cm.InvokeCommand(&info);
        let _ = DestroyMenu(menu);
    }
}

/// Create "New folder" / "New Text Document.txt" on the Desktop (unique name). Returns its file name.
pub fn new_item(folder: bool) -> Option<String> {
    let dir = desktop_path()?;
    let (stem, ext) = if folder { ("New folder", "") } else { ("New Text Document", ".txt") };
    for i in 1..200 {
        let name = if i == 1 { format!("{stem}{ext}") } else { format!("{stem} ({i}){ext}") };
        let p = dir.join(&name);
        if p.exists() { continue; }
        let ok = if folder { std::fs::create_dir(&p).is_ok() } else { std::fs::File::create_new(&p).is_ok() };
        return ok.then_some(name);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::full_name;
    use std::path::Path;

    #[test]
    fn hidden_endings_survive_a_rename() {
        let f = |p: &str, shown: &str, new: &str| full_name(Some(Path::new(p)), shown, new);
        assert_eq!(f("Chrome.lnk", "Chrome", "Browser"), "Browser.lnk");
        assert_eq!(f("Tool 1.2.LNK", "Tool 1.2", "Tool 1.3"), "Tool 1.3.LNK");
        assert_eq!(f("File Explorer.lnk", "Explorer", "Files"), "Files.lnk", "a translated name");
        assert_eq!(f("a.txt", "a.txt", "b"), "b", "a visible ending may be removed");
        assert_eq!(f("a.txt", "a.txt", "b.md"), "b.md");
        assert_eq!(f("a.txt", "a", "b.TXT"), "b.TXT");
        assert_eq!(f("README", "README", "x"), "x");
        assert_eq!(full_name(None, "This PC", "My PC"), "My PC");
    }
}
