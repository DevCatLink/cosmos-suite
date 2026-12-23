//! "Import Windows taskbar pins" for Cosmos Taskbar's pin list: the shortcuts in Windows' own
//! taskbar pin folder, resolved to their exe and/or AppUserModelID (Store apps have only the latter).
//! The same rules as Cosmos Taskbar's own import (apps/taskbar/src/config.rs).

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

fn norm(p: &str) -> String { p.trim_start_matches(r"\\?\").replace('/', "\\").to_lowercase() }

/// A shortcut's target exe and explicit AppUserModelID.
fn resolve(p: &Path) -> Option<(Option<String>, Option<String>)> {
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, ShellLink};
    use windows::core::{HSTRING, Interface};
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        let target = link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()
            .map(|_| String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]))
            .filter(|s| s.to_lowercase().ends_with(".exe"));
        let aumid = link.cast::<IPropertyStore>().ok().and_then(|st| {
            // PKEY_AppUserModel_ID
            let key = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
            let v = st.GetValue(&key).ok()?;
            let s = StructuredStorage::PropVariantToStringAlloc(&v).ok()?;
            let out = s.to_string().ok();
            CoTaskMemFree(Some(s.0 as _));
            out.filter(|s| !s.is_empty())
        });
        Some((target, aumid))
    }
}

/// Add the Windows taskbar's pins that `pins` doesn't have yet (same JSON shape as Galaxy
/// Taskbar's `pins`). Returns how many were added.
pub fn import_windows_pins(pins: &mut Vec<Value>) -> usize {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar")) else { return 0 };
    let Ok(rd) = std::fs::read_dir(&dir) else { return 0 };
    let has = |pins: &[Value], key: &str, val: &str| pins.iter().any(|q| q.get(key).and_then(Value::as_str).is_some_and(|x| norm(x) == norm(val)));
    let mut n = 0;
    for e in rd.flatten() {
        let p = e.path();
        if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { continue; }
        let Some((target, aumid)) = resolve(&p) else { continue };
        if target.is_none() && aumid.is_none() { continue; }
        if target.as_deref().is_some_and(|t| has(pins, "path", t)) || aumid.as_deref().is_some_and(|a| has(pins, "aumid", a)) { continue; }
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        pins.push(json!({"name": name, "aumid": aumid, "path": target, "suite": false}));
        n += 1;
    }
    n
}
