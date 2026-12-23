//! Start menu entries for the Cosmos Studio apps, so Windows search and other launchers find them:
//! `%APPDATA%\Microsoft\Windows\Start Menu\Programs\Cosmos Suite\Cosmos <App>.lnk` (this user only; the video editor's is
//! "Cosmos Studio.lnk"). Entries in the folder used until 1.2.2, "Cosmos Studio", move here, and that
//! folder goes once it's empty.
//! Kept in sync on every check and after every install: missing or wrong ones are (re)written,
//! entries of apps that aren't installed any more are removed. Only our own `Cosmos <App>.lnk`
//! files in that folder are ever touched. A shortcut's hotkey (Cosmos Tasks puts its "open Galaxy
//! Tasks" key on its own entry) is kept when it's repaired.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{IShellLinkW, SHCNE_CREATE, SHCNE_DELETE, SHCNF_PATHW, SHChangeNotify, ShellLink};
use windows::core::{HSTRING, Interface};

use galaxy_update::paths::Paths;
use galaxy_update::suite;

/// PKEY_AppUserModel_ID
const PKEY_AUMID: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 };

/// Apps without a Start menu entry: Cosmos Index is a worker with no window.
const NO_ENTRY: &[&str] = &["Index"];
/// Apps that don't set an AppUserModelID of their own (read from their code, December 2026): their
/// shortcut gets none either, or Windows would group their windows under a different taskbar entry.
const NO_AUMID: &[&str] = &["Video", "Index", "Relay"];

pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Cosmos Suite")
}
/// The folders used before the suite was called Cosmos, newest first.
fn old_folders() -> [PathBuf; 2] { ["Galaxy Suite", "Galaxy Studio"].map(|n| folder().with_file_name(n)) } // COSMOS-KEEP
/// Entries under earlier names, in those folders.
fn old_lnks_of(app: &str) -> Vec<PathBuf> {
    old_folders().iter().flat_map(|d| suite::old_names(app).into_iter().map(|n| d.join(format!("{n}.lnk")))).collect()
}

fn lnk_of(app: &str) -> PathBuf { folder().join(format!("{}.lnk", suite::display_name(app))) }

fn aumid_of(app: &str) -> Option<String> { (!NO_AUMID.contains(&app)).then(|| format!("GalaxyStudio.{app}")) }

fn wide_str(buf: &[u16]) -> String { String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]) }

/// What an existing shortcut says: (target, working dir, icon, AUMID, hotkey).
fn read(p: &Path) -> Option<(String, String, String, Option<String>, u16)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut t = [0u16; 520];
        link.GetPath(&mut t, std::ptr::null_mut(), 0).ok()?;
        let mut d = [0u16; 520];
        let _ = link.GetWorkingDirectory(&mut d);
        let mut i = [0u16; 520];
        let mut idx = 0i32;
        let _ = link.GetIconLocation(&mut i, &mut idx);
        let aumid = link.cast::<IPropertyStore>().ok().and_then(|s| s.GetValue(&PKEY_AUMID).ok())
            .map(|v| v.to_string()).filter(|s| !s.is_empty());
        Some((wide_str(&t), wide_str(&d), wide_str(&i), aumid, link.GetHotkey().unwrap_or(0)))
    }
}

fn write(p: &Path, app: &str, exe: &Path, hotkey: u16) -> windows::core::Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(exe.as_os_str()))?;
        if let Some(d) = exe.parent() { link.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?; }
        link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0)?;
        link.SetDescription(&HSTRING::from(format!("{} (Cosmos Suite)", suite::display_name(app))))?;
        if let Some(id) = aumid_of(app) {
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&PKEY_AUMID, &PROPVARIANT::from(id.as_str()))?;
            store.Commit()?;
        }
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(p.as_os_str()), true)?;
        // the key in a second save: a new file that already has one can leave Windows not listening for it
        if hotkey != 0 {
            link.SetHotkey(hotkey)?;
            file.Save(&HSTRING::from(p.as_os_str()), true)?;
        }
        Ok(())
    }
}

fn notify(p: &Path, event: windows::Win32::UI::Shell::SHCNE_ID) {
    let h = HSTRING::from(p.as_os_str());
    unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(h.as_ptr() as _), None); }
}

fn remove_old(lnk: &Path, changed: &mut Vec<String>) {
    if lnk.exists() && std::fs::remove_file(lnk).is_ok() { notify(lnk, SHCNE_DELETE); changed.push(format!("removed {}", lnk.display())); }
}

/// Bring the folder in line with what's installed (`on`) or remove our entries (`!on`).
/// Returns what changed, for the log. Safe on any thread (initialises COM for itself).
pub fn sync(p: &Paths, root: &Path, on: bool) -> Vec<String> {
    let _com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut changed = vec![];
    // a backup or test copy of Cosmos Update doesn't know the apps' folders: it leaves the entries alone
    if on && !suite::in_own_folder(suite::SELF, &std::env::current_exe().unwrap_or_default()) { return changed; }
    for a in suite::APPS {
        let lnk = lnk_of(a.id);
        let exe = if a.id == suite::SELF { std::env::current_exe().unwrap_or_default() } else { suite::exe_path(p, root, a.id) };
        let want = on && exe.is_file() && !NO_ENTRY.contains(&a.id);
        if !want {
            for old in old_lnks_of(a.id) { remove_old(&old, &mut changed); }
            if lnk.exists() && std::fs::remove_file(&lnk).is_ok() { notify(&lnk, SHCNE_DELETE); changed.push(format!("removed {}", lnk.display())); }
            continue;
        }
        let exe_s = exe.display().to_string();
        let dir_s = exe.parent().map(|d| d.display().to_string()).unwrap_or_default();
        // an entry from before the new names: keep its hotkey, then remove it
        let old = old_lnks_of(a.id);
        let current = read(&lnk);
        let hotkey = current.iter().cloned().chain(old.iter().filter_map(|o| read(o))).map(|c| c.4).find(|k| *k != 0).unwrap_or(0);
        let ok = current.as_ref().is_some_and(|(t, d, i, id, key)| *key == hotkey && t.eq_ignore_ascii_case(&exe_s) && d.eq_ignore_ascii_case(&dir_s)
            && i.eq_ignore_ascii_case(&exe_s) && *id == aumid_of(a.id));
        if ok { for o in &old { remove_old(o, &mut changed); } continue; }
        let _ = std::fs::create_dir_all(folder());
        // removed first, or Windows wouldn't give its hotkey to the new entry
        for o in &old { remove_old(o, &mut changed); }
        match write(&lnk, a.id, &exe, hotkey) {
            Ok(()) => { notify(&lnk, SHCNE_CREATE); changed.push(format!("wrote {}", lnk.display())); }
            Err(e) => changed.push(format!("couldn't write {}: {}", lnk.display(), e.message())),
        }
    }
    // the folder goes when nothing is left in it (never anything that isn't ours)
    for f in old_folders() { if std::fs::read_dir(&f).is_ok_and(|mut d| d.next().is_none()) { let _ = std::fs::remove_dir(&f); } }
    if !on && std::fs::read_dir(folder()).is_ok_and(|mut d| d.next().is_none()) { let _ = std::fs::remove_dir(folder()); }
    for c in &changed { galaxy_update::paths::log(p, &format!("start menu: {c}")); }
    changed
}
