//! Small registry layer. Values are read and written as `Val`, which is also what the undo journal
//! stores, so "put the previous value back" is the same call as "change it".

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::*;
use windows::core::{HSTRING, PCWSTR};

pub use crate::pure::journal::{Hive, Val};

impl Hive {
    fn h(self) -> HKEY { match self { Hive::Hkcu => HKEY_CURRENT_USER, Hive::Hklm => HKEY_LOCAL_MACHINE } }
    pub fn name(self) -> &'static str { match self { Hive::Hkcu => "HKCU", Hive::Hklm => "HKLM" } }
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(Some(0)).collect() }

fn try_open(hive: Hive, key: &str, access: REG_SAM_FLAGS) -> Result<HKEY, WIN32_ERROR> {
    let mut hk = HKEY::default();
    let r = unsafe { RegOpenKeyExW(hive.h(), &HSTRING::from(key), None, access, &mut hk) };
    if r == ERROR_SUCCESS { Ok(hk) } else { Err(r) }
}

fn open(hive: Hive, key: &str, access: REG_SAM_FLAGS) -> Option<HKEY> { try_open(hive, key, access).ok() }

pub fn get(hive: Hive, key: &str, name: &str) -> Val {
    let Some(hk) = open(hive, key, KEY_READ) else { return Val::None };
    let n = HSTRING::from(name);
    let mut ty = REG_VALUE_TYPE::default();
    let mut len = 0u32;
    unsafe {
        if RegQueryValueExW(hk, &n, None, Some(&mut ty), None, Some(&mut len)) != ERROR_SUCCESS { let _ = RegCloseKey(hk); return Val::None; }
        let (mut buf, mut r) = (vec![], ERROR_MORE_DATA);
        // the value may grow between asking for its size and reading it
        for _ in 0..5 {
            buf = vec![0u8; len as usize + 2];
            len = buf.len() as u32;
            r = RegQueryValueExW(hk, &n, None, Some(&mut ty), Some(buf.as_mut_ptr()), Some(&mut len));
            if r != ERROR_MORE_DATA { break; }
        }
        let _ = RegCloseKey(hk);
        if r != ERROR_SUCCESS { return Val::None; }
        buf.truncate(len as usize);
        match ty {
            REG_DWORD if buf.len() >= 4 => Val::Dword(u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])),
            REG_SZ | REG_EXPAND_SZ => {
                let w: Vec<u16> = buf.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
                let t = String::from_utf16_lossy(&w);
                if ty == REG_SZ { Val::Sz(t) } else { Val::Expand(t) }
            }
            REG_BINARY => Val::Bin(buf),
            t => Val::Raw(t.0, buf),
        }
    }
}

pub fn dword(hive: Hive, key: &str, name: &str) -> Option<u32> {
    match get(hive, key, name) { Val::Dword(v) => Some(v), _ => None }
}

pub fn string(hive: Hive, key: &str, name: &str) -> Option<String> {
    match get(hive, key, name) { Val::Sz(v) | Val::Expand(v) => Some(v), _ => None }
}

/// Write (or with `Val::None` delete) a value; creates the key when needed.
pub fn set(hive: Hive, key: &str, name: &str, v: &Val) -> Result<(), String> {
    unsafe {
        if let Val::None = v {
            let hk = match try_open(hive, key, KEY_SET_VALUE) {
                Ok(k) => k,
                Err(e) if e == ERROR_FILE_NOT_FOUND => return Ok(()), // no key: the value isn't there either
                Err(e) => return Err(format!("{}\\{key}: error {}", hive.name(), e.0)),
            };
            let r = RegDeleteValueW(hk, &HSTRING::from(name));
            let _ = RegCloseKey(hk);
            return if r == ERROR_SUCCESS || r == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("{}\\{key}\\{name}: error {}", hive.name(), r.0)) };
        }
        let mut hk = HKEY::default();
        let r = RegCreateKeyExW(hive.h(), &HSTRING::from(key), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut hk, None);
        if r != ERROR_SUCCESS { return Err(format!("{}\\{key}: error {}", hive.name(), r.0)); }
        let n = HSTRING::from(name);
        let np = if name.is_empty() { PCWSTR::null() } else { PCWSTR(n.as_ptr()) };
        let r = match v {
            Val::Dword(d) => RegSetValueExW(hk, np, None, REG_DWORD, Some(&d.to_le_bytes())),
            Val::Sz(s) | Val::Expand(s) => {
                let w = wide(s);
                RegSetValueExW(hk, np, None, if matches!(v, Val::Sz(_)) { REG_SZ } else { REG_EXPAND_SZ }, Some(std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2)))
            }
            Val::Bin(b) => RegSetValueExW(hk, np, None, REG_BINARY, Some(b)),
            Val::Raw(t, b) => RegSetValueExW(hk, np, None, REG_VALUE_TYPE(*t), Some(b)),
            Val::None => unreachable!(),
        };
        let _ = RegCloseKey(hk);
        if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("{}\\{key}\\{name}: error {}", hive.name(), r.0)) }
    }
}

/// Value names under a key.
pub fn values(hive: Hive, key: &str) -> Vec<String> {
    let Some(hk) = open(hive, key, KEY_READ) else { return vec![] };
    let mut out = vec![];
    let mut i = 0;
    let mut buf = vec![0u16; 16384]; // the longest name the registry allows
    loop {
        let mut n = buf.len() as u32;
        let r = unsafe { RegEnumValueW(hk, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None) };
        if r != ERROR_SUCCESS { break; }
        out.push(String::from_utf16_lossy(&buf[..n as usize]));
        i += 1;
    }
    unsafe { let _ = RegCloseKey(hk); }
    out
}

/// Subkey names under a key.
pub fn subkeys(hive: Hive, key: &str) -> Vec<String> {
    let Some(hk) = open(hive, key, KEY_READ) else { return vec![] };
    let mut out = vec![];
    let mut i = 0;
    let mut buf = vec![0u16; 16384]; // the longest name the registry allows
    loop {
        let mut n = buf.len() as u32;
        let r = unsafe { RegEnumKeyExW(hk, i, Some(windows::core::PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None) };
        if r != ERROR_SUCCESS { break; }
        out.push(String::from_utf16_lossy(&buf[..n as usize]));
        i += 1;
    }
    unsafe { let _ = RegCloseKey(hk); }
    out
}

/// Delete a key tree (only used for keys Cosmos Settings itself created, e.g. default-app registrations).
pub fn delete_tree(hive: Hive, key: &str) {
    unsafe { let _ = RegDeleteTreeW(hive.h(), &HSTRING::from(key)); }
}
