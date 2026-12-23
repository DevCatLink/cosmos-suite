//! "Open in Cosmos Files" for folders and drives (per user, HKCU only, no admin), and the optional,
//! off-by-default switch that makes it the default action for folders. The switch remembers what
//! was there before and puts exactly that back when it is turned off.
//!
//! Keys written (all under HKCU\Software\Classes):
//!   Directory\shell\GalaxyFiles, Drive\shell\GalaxyFiles, Directory\Background\shell\GalaxyFiles
//!   (+ Directory\shell and Drive\shell default value = "GalaxyFiles" only while the switch is on)
//!   GalaxyStudio.Files.zip and .rar, and their names under .zip\OpenWithProgids and .rar\OpenWithProgids
//! Cosmos Settings writes and removes the same ones for .zip and .rar: change both together.
//! For Windows' "Default apps": HKCU\Software\GalaxyStudio\Files\Capabilities, RegisteredApplications.
//! Bookkeeping: HKCU\Software\GalaxyStudio\Files (PrevDirectoryShell / PrevDriveShell).

use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR};

const VERB: &str = "GalaxyFiles";
const LABEL: &str = "Open in Cosmos Files";
const APP_KEY: &str = r"Software\GalaxyStudio\Files";
const APP_NAME: &str = "Cosmos Files";
/// Name of the default-app entry in the registry, kept from before the suite was called Cosmos.
const REG_NAME: &str = "Galaxy Files";
const REGISTERED: &str = r"Software\RegisteredApplications";
/// Archives that open like folders: (extension, program id, what Windows calls the type).
const ARCHIVES: [(&str, &str, &str); 2] = [(".zip", "GalaxyStudio.Files.zip", "ZIP archive"), (".rar", "GalaxyStudio.Files.rar", "RAR archive")];

fn utf16_bytes(s: &str) -> Vec<u8> { s.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect() }

fn set(key: &str, name: Option<&str>, value: &str) -> bool {
    unsafe {
        let mut hk = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut hk, None).is_err() { return false; }
        let n = name.map(HSTRING::from);
        let ok = RegSetValueExW(hk, n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null()), None, REG_SZ, Some(&utf16_bytes(value))).is_ok();
        let _ = RegCloseKey(hk);
        ok
    }
}

fn get(key: &str, name: Option<&str>) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let n = name.map(HSTRING::from);
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null()),
            RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)).ok().ok()?;
        let s = &buf[..(len as usize / 2).saturating_sub(1)];
        Some(String::from_utf16_lossy(s))
    }
}

fn delete_value(key: &str, name: Option<&str>) {
    unsafe {
        let mut hk = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, KEY_WRITE, &mut hk).is_ok() {
            let n = name.map(HSTRING::from);
            let _ = RegDeleteValueW(hk, n.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null()));
            let _ = RegCloseKey(hk);
        }
    }
}

fn delete_tree(key: &str) { unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)); let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key)); } }

fn notify() { unsafe { windows::Win32::UI::Shell::SHChangeNotify(windows::Win32::UI::Shell::SHCNE_ASSOCCHANGED, windows::Win32::UI::Shell::SHCNF_IDLIST, None, None); } }

/// Is the "Open in Cosmos Files" verb registered (for this exe)?
pub fn verb_registered() -> bool {
    let exe = super::exe_path().display().to_string();
    get(&format!(r"Software\Classes\Directory\shell\{VERB}\command"), None).is_some_and(|c| c.contains(&exe))
}

/// Add "Open in Cosmos Files" to folders, drives and folder backgrounds.
pub fn register_verb() -> Result<(), String> {
    let exe = super::exe_path().display().to_string();
    let icon = format!("\"{exe}\",0");
    let mut ok = true;
    for (class, arg) in [("Directory", "%1"), ("Drive", "%1"), (r"Directory\Background", "%V")] {
        let k = format!(r"Software\Classes\{class}\shell\{VERB}");
        ok &= set(&k, None, LABEL);
        ok &= set(&k, Some("Icon"), &icon);
        ok &= set(&format!(r"{k}\command"), None, &format!("\"{exe}\" \"{arg}\""));
    }
    let app = r"Software\Classes\Applications\GalaxyFiles.exe";
    ok &= set(app, Some("FriendlyAppName"), "Cosmos Files");
    ok &= set(APP_KEY, Some("Exe"), &exe);
    notify();
    if ok { Ok(()) } else { Err("Some registry entries couldn't be written.".into()) }
}

/// Remove the verb (and the default switch, restoring what was there).
pub fn unregister_verb() {
    let _ = set_default(false);
    for class in ["Directory", "Drive", r"Directory\Background"] { delete_tree(&format!(r"Software\Classes\{class}\shell\{VERB}")); }
    delete_tree(r"Software\Classes\Applications\GalaxyFiles.exe");
    delete_value(APP_KEY, Some("Exe"));
    notify();
}

/// Is Cosmos Files the default action for folders (the switch)?
pub fn is_default() -> bool {
    get(r"Software\Classes\Directory\shell", None).is_some_and(|v| v == VERB)
}

/// The off-by-default switch: double-clicking a folder anywhere in Windows opens Cosmos Files.
/// Turning it off restores the previous per-user value exactly (usually: none, i.e. Explorer).
pub fn set_default(on: bool) -> Result<(), String> {
    if on {
        register_verb()?;
        for class in ["Directory", "Drive"] {
            let k = format!(r"Software\Classes\{class}\shell");
            let prev_name = format!("Prev{class}Shell");
            if get(APP_KEY, Some(&prev_name)).is_none() {
                // "-" = there was no per-user value
                let prev = get(&k, None).filter(|v| v != VERB).unwrap_or_else(|| "-".into());
                set(APP_KEY, Some(&prev_name), &prev);
            }
            if !set(&k, None, VERB) { return Err("Windows didn't let us change the folder default.".into()); }
        }
    } else {
        for class in ["Directory", "Drive"] {
            let k = format!(r"Software\Classes\{class}\shell");
            let prev_name = format!("Prev{class}Shell");
            match get(APP_KEY, Some(&prev_name)) {
                Some(p) if p != "-" => { set(&k, None, &p); }
                _ => { if get(&k, None).is_some_and(|v| v == VERB) { delete_value(&k, None); } }
            }
            delete_value(APP_KEY, Some(&prev_name));
        }
    }
    notify();
    Ok(())
}

/// Can Windows offer Cosmos Files (this exe) for .zip and .rar?
pub fn archives_registered() -> bool {
    let exe = super::exe_path().display().to_string();
    get(REGISTERED, Some(REG_NAME)).is_some()
        && ARCHIVES.iter().all(|(_, id, _)| get(&format!(r"Software\Classes\{id}\shell\open\command"), None).is_some_and(|c| c.contains(&exe)))
}

/// Offer Cosmos Files for .zip and .rar. That doesn't make it the default: Windows lets only the
/// user choose that, on the page `choose_defaults` opens.
pub fn register_archives() -> Result<(), String> {
    let exe = super::exe_path().display().to_string();
    let icon = format!("\"{exe}\",0");
    let caps = format!(r"{APP_KEY}\Capabilities");
    let mut ok = set(&caps, Some("ApplicationName"), APP_NAME);
    ok &= set(&caps, Some("ApplicationDescription"), "Fast file explorer of Cosmos Suite. Opens ZIP and RAR files like folders.");
    ok &= set(&caps, Some("ApplicationIcon"), &icon);
    for (ext, id, name) in ARCHIVES {
        let k = format!(r"Software\Classes\{id}");
        ok &= set(&k, None, name);
        ok &= set(&k, Some("FriendlyTypeName"), name);
        ok &= set(&format!(r"{k}\DefaultIcon"), None, &icon);
        ok &= set(&format!(r"{k}\shell\open"), Some("FriendlyAppName"), APP_NAME);
        ok &= set(&format!(r"{k}\shell\open\command"), None, &format!("\"{exe}\" \"%1\""));
        ok &= set(&format!(r"{caps}\FileAssociations"), Some(ext), id);
        ok &= set(&format!(r"Software\Classes\{ext}\OpenWithProgids"), Some(id), "");
    }
    ok &= set(REGISTERED, Some(REG_NAME), &caps);
    notify();
    if ok { Ok(()) } else { Err("Some registry entries couldn't be written.".into()) }
}

/// Remove what `register_archives` wrote. Windows then goes back to its own program for them.
pub fn unregister_archives() {
    for (ext, id, _) in ARCHIVES {
        delete_tree(&format!(r"Software\Classes\{id}"));
        delete_value(&format!(r"Software\Classes\{ext}\OpenWithProgids"), Some(id));
    }
    delete_tree(&format!(r"{APP_KEY}\Capabilities"));
    delete_value(REGISTERED, Some(REG_NAME));
    notify();
}

/// Windows' own page where the user picks Cosmos Files for .zip and .rar.
pub fn choose_defaults() {
    use windows::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    unsafe { ShellExecuteW(None, windows::core::w!("open"), windows::core::w!("ms-settings:defaultapps?registeredAppUser=Galaxy%20Files"), None, None, SW_SHOWNORMAL); }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes to the real registry of the account it runs in, so only by hand (Wine).
    #[test]
    #[ignore]
    fn archives_come_and_go() {
        set(r"Software\Classes\.zip\OpenWithProgids", Some("SomeoneElse"), "");
        assert!(!archives_registered());
        register_archives().unwrap();
        assert!(archives_registered());
        assert_eq!(get(r"Software\GalaxyStudio\Files\Capabilities\FileAssociations", Some(".rar")).as_deref(), Some("GalaxyStudio.Files.rar"));
        // the folder menu entry is a thing of its own
        register_verb().unwrap();
        unregister_verb();
        assert!(archives_registered());
        unregister_archives();
        assert!(!archives_registered());
        for (key, name) in [(r"Software\Classes\GalaxyStudio.Files.zip", None), (r"Software\GalaxyStudio\Files\Capabilities", Some("ApplicationName")), (REGISTERED, Some(REG_NAME)), (r"Software\Classes\.zip\OpenWithProgids", Some("GalaxyStudio.Files.zip"))] {
            assert_eq!(get(key, name), None, "{key}");
        }
        assert!(get(r"Software\Classes\.zip\OpenWithProgids", Some("SomeoneElse")).is_some());
        delete_value(r"Software\Classes\.zip\OpenWithProgids", Some("SomeoneElse"));
    }
}
