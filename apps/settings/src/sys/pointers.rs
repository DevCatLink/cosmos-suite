//! The mouse pointers (per user): the values of `Control Panel\Cursors`, which Windows reads at sign-in
//! and again on SPI_SETCURSORS. Ours are unpacked to a folder that updates don't replace, because
//! Windows keeps the paths. Writing files: worker threads only.

use std::path::Path;

use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

use crate::pure::pointers::{ROLES, files, is_ours};
use crate::reg::{self, Hive, Val};

const KEY: &str = r"Control Panel\Cursors";
const SOURCE: &str = "Scheme Source";

/// Our pointers are the ones in use.
pub fn on() -> bool { reg::string(Hive::Hkcu, KEY, ROLES[0].0).is_some_and(|p| is_ours(&p)) }

/// All values a pointer set uses, for the undo journal ("" = the name of the set).
pub fn current() -> Vec<(String, Val)> {
    ROLES.iter().map(|r| r.0).chain(["", SOURCE]).map(|n| (n.to_string(), reg::get(Hive::Hkcu, KEY, n))).collect()
}

pub fn restore(values: &[(String, Val)]) -> Result<(), String> {
    for (n, v) in values { reg::set(Hive::Hkcu, KEY, n, v)?; }
    unsafe { SystemParametersInfoW(SPI_SETCURSORS, 0, None, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }
        .map_err(|e| format!("saved, but Windows shows the pointers only after the next sign-in ({})", e.message()))
}

pub fn set(on: bool) -> Result<(), String> {
    if !on { return restore(&earlier().unwrap_or_else(windows_default)); }
    let dir = super::shell::data_dir().join("Pointers");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (name, data) in files()? {
        let p = dir.join(&name);
        if std::fs::read(&p).is_ok_and(|b| b == data) { continue; }
        std::fs::write(&p, &data).map_err(|e| format!("{name}: {e}"))?;
    }
    // nothing is changed unless Windows can read every one
    for (_, name, _) in ROLES { readable(&dir.join(name)).map_err(|e| format!("Windows can't read {name}: {e}"))?; }
    let ours = |file: &str| Val::Expand(dir.join(file).to_string_lossy().into_owned());
    restore(&set_of("Cosmos", 1, |r| ours(r.1)))
}

fn readable(p: &Path) -> Result<(), String> {
    unsafe {
        let h = LoadImageW(None, &HSTRING::from(p), IMAGE_CURSOR, 0, 0, LR_LOADFROMFILE | LR_DEFAULTSIZE).map_err(|e| e.message())?;
        let _ = DestroyCursor(HCURSOR(h.0));
    }
    Ok(())
}

/// `source`: 1 = a set of the user, 2 = one of Windows.
fn set_of(name: &str, source: u32, file: impl Fn(&(&str, &str, &str)) -> Val) -> Vec<(String, Val)> {
    let mut v: Vec<(String, Val)> = ROLES.iter().map(|r| (r.0.to_string(), file(r))).collect();
    v.push((String::new(), Val::Sz(name.into())));
    v.push((SOURCE.into(), Val::Dword(source)));
    v
}

fn windows_default() -> Vec<(String, Val)> {
    set_of("Windows Default", 2, |r| Val::Expand(if r.2.is_empty() { String::new() } else { format!(r"%SystemRoot%\cursors\{}", r.2) }))
}

/// The pointers from before our set was turned on with the scripts of its first ZIP, which kept them in a file.
fn earlier() -> Option<Vec<(String, Val)>> {
    let p = Path::new(&std::env::var_os("LOCALAPPDATA")?).join("Galaxy Cursors").join("before.json");
    let b = std::fs::read(p).ok()?;
    // Windows PowerShell writes a byte order mark
    let old: serde_json::Value = serde_json::from_slice(b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b)).ok()?;
    let val = |n: &str| {
        let v = &old[if n.is_empty() { "(name)" } else { n }];
        match (v["kind"].as_str(), &v["value"]) {
            (Some("ExpandString"), x) => Val::Expand(x.as_str().unwrap_or("").into()),
            (Some("String"), x) => Val::Sz(x.as_str().unwrap_or("").into()),
            (Some("DWord"), x) => Val::Dword(x.as_u64().unwrap_or(0) as u32),
            _ => Val::None,
        }
    };
    Some(ROLES.iter().map(|r| r.0).chain(["", SOURCE]).map(|n| (n.to_string(), val(n))).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Changes the pointers of the user who runs it, so only on request: `--ignored`. The results of
    /// set and restore aren't looked at, because Wine doesn't know SPI_SETCURSORS; the values are.
    #[test]
    #[ignore]
    fn on_and_back() {
        let before = current();
        let _ = set(true);
        assert!(on());
        assert!(current().iter().take(ROLES.len()).all(|(_, v)| matches!(v, Val::Expand(p) if Path::new(p).is_file())));
        let _ = restore(&before);
        assert_eq!(current(), before);
        // without an earlier set to go back to: Windows' own
        let _ = set(true);
        let _ = set(false);
        assert!(!on());
        assert_eq!(current(), windows_default());
        let _ = restore(&before);
    }
}
