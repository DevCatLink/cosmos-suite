//! Small registry layer. Values are read and written as `Val`, so "put the previous value back" is the
//! same call as "change it".

use windows::Win32::Foundation::{ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR, PWSTR};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hive { Hkcu, Hklm }

impl Hive {
    fn h(self) -> HKEY { match self { Hive::Hkcu => HKEY_CURRENT_USER, Hive::Hklm => HKEY_LOCAL_MACHINE } }
    pub fn name(self) -> &'static str { match self { Hive::Hkcu => "HKCU", Hive::Hklm => "HKLM" } }
}

/// A registry value, or its absence (`None`), which `set` restores by deleting the value.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Val { None, Dword(u32), Sz(String), Bin(Vec<u8>) }

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

fn open(hive: Hive, key: &str, access: REG_SAM_FLAGS) -> Option<HKEY> {
    let mut hk = HKEY::default();
    let r = unsafe { RegOpenKeyExW(hive.h(), &HSTRING::from(key), None, access, &mut hk) };
    (r == ERROR_SUCCESS).then_some(hk)
}

pub fn get(hive: Hive, key: &str, name: &str) -> Val {
    let Some(hk) = open(hive, key, KEY_READ) else { return Val::None };
    let n = HSTRING::from(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len = 0u32;
    unsafe {
        if RegQueryValueExW(hk, &n, None, Some(&mut ty), None, Some(&mut len)) != ERROR_SUCCESS { let _ = RegCloseKey(hk); return Val::None; }
        let mut buf = vec![0u8; len as usize + 2];
        let r = RegQueryValueExW(hk, &n, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len));
        let _ = RegCloseKey(hk);
        if r != ERROR_SUCCESS { return Val::None; }
        buf.truncate(len as usize);
        match ty {
            REG_DWORD if buf.len() >= 4 => Val::Dword(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            REG_SZ | REG_EXPAND_SZ => {
                let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                Val::Sz(String::from_utf16_lossy(&w))
            }
            _ => Val::Bin(buf),
        }
    }
}

pub fn dword(hive: Hive, key: &str, name: &str) -> Option<u32> {
    match get(hive, key, name) { Val::Dword(v) => Some(v), _ => None }
}

pub fn string(hive: Hive, key: &str, name: &str) -> Option<String> {
    match get(hive, key, name) { Val::Sz(v) => Some(v), _ => None }
}

/// Write (or with `Val::None` delete) a value; creates the key when needed.
pub fn set(hive: Hive, key: &str, name: &str, v: &Val) -> Result<(), String> {
    unsafe {
        if let Val::None = v {
            let Some(hk) = open(hive, key, KEY_SET_VALUE) else { return Ok(()) };
            let r = RegDeleteValueW(hk, &HSTRING::from(name));
            let _ = RegCloseKey(hk);
            return if r == ERROR_SUCCESS || r.0 == 2 { Ok(()) } else { Err(format!("{}\\{key}\\{name}: error {}", hive.name(), r.0)) };
        }
        let mut hk = HKEY::default();
        let r = RegCreateKeyExW(hive.h(), &HSTRING::from(key), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut hk, None);
        if r != ERROR_SUCCESS { return Err(format!("{}\\{key}: error {}", hive.name(), r.0)); }
        let n = HSTRING::from(name);
        let np = if name.is_empty() { PCWSTR::null() } else { PCWSTR(n.as_ptr()) };
        let r = match v {
            Val::Dword(d) => RegSetValueExW(hk, np, None, REG_DWORD, Some(&d.to_le_bytes())),
            Val::Sz(s) => {
                let w = wide(s);
                RegSetValueExW(hk, np, None, REG_SZ, Some(std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2)))
            }
            Val::Bin(b) => RegSetValueExW(hk, np, None, REG_BINARY, Some(b)),
            Val::None => unreachable!(),
        };
        let _ = RegCloseKey(hk);
        if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("{}\\{key}\\{name}: error {}", hive.name(), r.0)) }
    }
}

/// The longest value name Windows allows, plus the closing zero (key names are shorter).
const NAME_MAX: usize = 16_384;

/// Names that `next(key, index, buffer, length)` lists until it fails.
fn names(hive: Hive, key: &str, next: impl Fn(HKEY, u32, PWSTR, &mut u32) -> WIN32_ERROR) -> Vec<String> {
    let Some(hk) = open(hive, key, KEY_READ) else { return vec![] };
    let mut out = vec![];
    let mut buf = vec![0u16; NAME_MAX];
    loop {
        let mut n = buf.len() as u32;
        if next(hk, out.len() as u32, PWSTR(buf.as_mut_ptr()), &mut n) != ERROR_SUCCESS { break; }
        out.push(String::from_utf16_lossy(&buf[..n as usize]));
    }
    unsafe { let _ = RegCloseKey(hk); }
    out
}

/// Value names under a key.
pub fn values(hive: Hive, key: &str) -> Vec<String> {
    names(hive, key, |hk, i, buf, n| unsafe { RegEnumValueW(hk, i, Some(buf), n, None, None, None, None) })
}

/// Subkey names under a key.
pub fn subkeys(hive: Hive, key: &str) -> Vec<String> {
    names(hive, key, |hk, i, buf, n| unsafe { RegEnumKeyExW(hk, i, Some(buf), n, None, None, None, None) })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A name may be up to 16,383 characters long; one long name must not hide the ones after it.
    #[test]
    fn long_value_names() {
        let key = r"Software\GalaxyTasksTest";
        let long = "x".repeat(900);
        for n in ["a", &long, "z"] { set(Hive::Hkcu, key, n, &Val::Dword(1)).unwrap(); }
        let mut v = values(Hive::Hkcu, key);
        v.sort();
        unsafe { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)); }
        assert_eq!(v, ["a".to_string(), long, "z".to_string()]);
    }
}
