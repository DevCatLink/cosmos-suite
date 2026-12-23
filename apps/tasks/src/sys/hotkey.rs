//! "Open Cosmos Tasks" keyboard shortcut without a resident process: a Start menu shortcut
//! (Programs\Cosmos Suite\Cosmos Tasks.lnk) whose Hotkey field Explorer listens for. Costs nothing
//! while Cosmos Tasks is closed. Ctrl+Shift+Esc itself can only be taken over with the Task
//! Manager replacement (sys/ifeo.rs).

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, RegisterHotKey, UnregisterHotKey};
use windows::Win32::UI::Shell::{IShellLinkW, SHCNE_CREATE, SHCNE_DELETE, SHCNE_ID, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify, ShellLink};
use windows::core::{HSTRING, Interface};

pub const MODS: [(&str, u8); 3] = [("Ctrl+Alt", 0x06), ("Ctrl+Shift", 0x03), ("Ctrl+Alt+Shift", 0x07)];
pub const KEYS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";

pub fn shortcut_path() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs\Cosmos Suite\Cosmos Tasks.lnk")
}

/// Where the shortcut was before the suite was called Cosmos; `set` moves it.
pub fn old_path() -> PathBuf {
    let [suite, studio] = ["Galaxy Suite", "Galaxy Studio"].map(|f| shortcut_path().parent().unwrap().with_file_name(f).join("Galaxy Tasks.lnk")); // COSMOS-KEEP
    if suite.exists() { suite } else { studio }
}

/// Give the Start menu shortcut the hotkey `mods` + letter, or with `None` take its key away. The
/// shortcut itself stays (it's how the Start menu finds the app), and an existing one is edited in
/// place: Cosmos Update stores the AppUserModelID in it. Call from a thread with COM initialised.
pub fn set(hotkey: Option<(u8, char)>) -> Result<(), String> { set_at(&shortcut_path(), &old_path(), hotkey) }

fn set_at(p: &Path, old: &Path, hotkey: Option<(u8, char)>) -> Result<(), String> {
    // only our own shortcut is moved, whatever else has that name stays
    let moving = current(old).is_some_and(|(target, _)| Path::new(&target).file_name().is_some_and(|n| n.eq_ignore_ascii_case("GalaxyTasks.exe")));
    if hotkey.is_none() && !p.exists() && !moving { return Ok(()); }
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let exe = super::shell::exe_path();
    let existed = p.exists();
    let word = hotkey.map_or(0, |(mods, key)| (mods as u16) << 8 | key.to_ascii_uppercase() as u16);
    let same = current(p).is_some_and(|(target, hk)| hk == word && target.eq_ignore_ascii_case(&exe.display().to_string()));
    if !moving && same && (word == 0 || listening(word)) { return Ok(()); }
    // Windows starts or stops listening only when a save changes the key inside the Start menu. So
    // the old shortcut gives its key up first, and the new one is saved without a key, then with it.
    if moving { write(old, old, &exe, 0)?; }
    write(if existed { p } else { old }, p, &exe, 0)?;
    if moving {
        std::fs::remove_file(old).map_err(|e| e.to_string())?;
        notify(old, SHCNE_DELETE);
    }
    notify(p, if existed { SHCNE_UPDATEITEM } else { SHCNE_CREATE });
    if word != 0 {
        write(p, p, &exe, word)?;
        notify(p, SHCNE_UPDATEITEM);
    }
    Ok(())
}

/// Save `from` (a new shortcut when it doesn't exist) as `to`, pointing at `exe` with the key `word`.
fn write(from: &Path, to: &Path, exe: &Path, word: u16) -> Result<(), String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.message())?;
        let file: IPersistFile = link.cast().map_err(|e| e.message())?;
        if from.exists() { let _ = file.Load(&HSTRING::from(from.as_os_str()), STGM_READ); }
        link.SetPath(&HSTRING::from(exe.as_os_str())).map_err(|e| e.message())?;
        if let Some(d) = exe.parent() { let _ = link.SetWorkingDirectory(&HSTRING::from(d.as_os_str())); }
        let _ = link.SetDescription(&HSTRING::from("Cosmos Tasks: processes, performance, startup apps and services"));
        let _ = link.SetIconLocation(&HSTRING::from(exe.as_os_str()), 0);
        link.SetHotkey(word).map_err(|e| e.message())?;
        file.Save(&HSTRING::from(to.as_os_str()), true).map_err(|e| e.message())
    }
}

/// Is the key taken, normally by Explorer for our shortcut? Asks for it and gives it straight back.
fn listening(word: u16) -> bool {
    let has = |bit: u16| word >> 8 & bit != 0;
    let mut mods = HOT_KEY_MODIFIERS(0);
    if has(1) { mods |= MOD_SHIFT; }
    if has(2) { mods |= MOD_CONTROL; }
    if has(4) { mods |= MOD_ALT; }
    const ID: i32 = 0x4754;
    unsafe {
        let free = RegisterHotKey(None, ID, mods, (word & 0xFF) as u32).is_ok();
        if free { let _ = UnregisterHotKey(None, ID); }
        !free
    }
}

fn notify(p: &Path, event: SHCNE_ID) {
    let h = HSTRING::from(p.as_os_str());
    unsafe { SHChangeNotify(event, SHCNF_PATHW, Some(h.as_ptr() as _), None); }
}

/// (target, hotkey word) of an existing shortcut.
fn current(p: &Path) -> Option<(String, u16)> {
    if !p.exists() { return None; }
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
        Some((String::from_utf16_lossy(&buf[..n]), link.GetHotkey().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Changing or removing the key must keep the shortcut and what others stored in it.
    #[test]
    fn edits_in_place() {
        unsafe { let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED); }
        let p = std::env::temp_dir().join("galaxy-tasks-hotkey-test.lnk");
        let old = p.with_file_name("galaxy-tasks-hotkey-test-old.lnk");
        let _ = (std::fs::remove_file(&p), std::fs::remove_file(&old));
        set_at(&p, &old, None).unwrap();
        assert!(!p.exists());
        set_at(&p, &old, Some((0x06, 'T'))).unwrap();
        assert_eq!(current(&p).unwrap().1, 0x0654);
        let link = |f: &dyn Fn(&IShellLinkW)| unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = l.cast().unwrap();
            file.Load(&HSTRING::from(p.as_os_str()), STGM_READWRITE).unwrap();
            f(&l);
            file.Save(&HSTRING::from(p.as_os_str()), true).unwrap();
        };
        link(&|l| unsafe { l.SetArguments(&HSTRING::from("--kept")).unwrap() });
        for (hk, word) in [(Some((0x03, 'K')), 0x034B), (None, 0)] {
            set_at(&p, &old, hk).unwrap();
            assert_eq!(current(&p).unwrap().1, word);
            link(&|l| unsafe {
                let mut b = [0u16; 64];
                l.GetArguments(&mut b).unwrap();
                assert!(String::from_utf16_lossy(&b).starts_with("--kept"));
            });
        }
        // the move from the old folder: same contents, new key, old file gone; a stranger's stays
        let exe = |target: &str| unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            let file: IPersistFile = l.cast().unwrap();
            file.Load(&HSTRING::from(p.as_os_str()), STGM_READ).unwrap();
            l.SetPath(&HSTRING::from(target)).unwrap();
            file.Save(&HSTRING::from(old.as_os_str()), false).unwrap();
            std::fs::remove_file(&p).unwrap();
        };
        exe(r"C:\Apps\GalaxyTasks\GalaxyTasks.exe");
        set_at(&p, &old, Some((0x06, 'T'))).unwrap();
        assert!(!old.exists());
        assert_eq!(current(&p).unwrap().1, 0x0654);
        link(&|l| unsafe {
            let mut b = [0u16; 64];
            l.GetArguments(&mut b).unwrap();
            assert!(String::from_utf16_lossy(&b).starts_with("--kept"));
        });
        exe(r"C:\Apps\Other\Other.exe");
        set_at(&p, &old, Some((0x06, 'T'))).unwrap();
        assert!(old.exists() && p.exists());
        let _ = (std::fs::remove_file(&p), std::fs::remove_file(&old));
    }
}
