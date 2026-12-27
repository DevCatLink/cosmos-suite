//! Finds out who leaves registry keys open. On the Book4 Edge the number of this process's open keys
//! grew by 30 to 40 at once, now and then, although everything here closes what it opens: Windows'
//! own parts, working in our process, keep them. This looks every few seconds (from the watchdog's
//! thread) and writes the names of the new keys to taskbar.log. The names say which part it is.
//! Only looks: nothing is closed.

use std::collections::{HashMap, HashSet};

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::GetCurrentProcess;

/// So many new keys at once, or since the last line, are worth a line.
const MANY: usize = 20;
/// Lines per run at most.
const LINES: u32 = 30;

#[repr(C)]
struct Entry { handle: usize, count: usize, pointers: usize, access: u32, kind: u32, attributes: u32, reserved: u32 }

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(process: HANDLE, class: u32, out: *mut core::ffi::c_void, len: u32, need: *mut u32) -> i32;
    fn NtQueryKey(key: HANDLE, class: u32, out: *mut core::ffi::c_void, len: u32, need: *mut u32) -> i32;
}

/// This process's open handles: (value, type number).
fn handles(buf: &mut Vec<u64>) -> Vec<(usize, u32)> {
    const PROCESS_HANDLE_INFORMATION: u32 = 51;
    const TOO_SMALL: i32 = 0xC000_0004_u32 as i32;
    if buf.is_empty() { buf.resize(12 << 10, 0); }
    for _ in 0..4 {
        let mut need = 0;
        let r = unsafe { NtQueryInformationProcess(GetCurrentProcess(), PROCESS_HANDLE_INFORMATION, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut need) };
        if r == TOO_SMALL && need < 16 << 20 { buf.resize((need as usize / 8 + 512).max(buf.len() + 512), 0); continue; }
        if r < 0 { return Vec::new(); }
        // the number of entries, a reserved field, then the entries
        let n = (buf[0] as usize).min((buf.len() - 2) * 8 / size_of::<Entry>());
        let list = unsafe { std::slice::from_raw_parts(buf.as_ptr().add(2) as *const Entry, n) };
        return list.iter().map(|e| (e.handle, e.kind)).collect();
    }
    Vec::new()
}

/// The number Windows gives the type "registry key" (it differs between versions): that of a key opened for this.
fn key_kind(buf: &mut Vec<u64>) -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW};
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, windows::core::w!("SOFTWARE"), None, KEY_READ, &mut k) }.ok().ok()?;
    let kind = handles(buf).into_iter().find(|h| h.0 == k.0 as usize).map(|h| h.1);
    unsafe { let _ = RegCloseKey(k); }
    kind
}

/// A key's full name. Another thread may close the key right now; then there is none.
fn name(h: usize) -> Option<String> {
    use windows::Win32::Foundation::{DUPLICATE_SAME_ACCESS, DuplicateHandle};
    unsafe {
        // through a copy, so that the number can't be reused meanwhile
        let mut copy = HANDLE::default();
        DuplicateHandle(GetCurrentProcess(), HANDLE(h as _), GetCurrentProcess(), &mut copy, 0, false, DUPLICATE_SAME_ACCESS).ok()?;
        let mut b = [0u32; 512];
        let mut need = 0;
        let r = NtQueryKey(copy, 3 /* KeyNameInformation */, b.as_mut_ptr() as _, size_of_val(&b) as u32, &mut need);
        let _ = CloseHandle(copy);
        if r < 0 { return None; }
        let n = (b[0] as usize / 2).min((b.len() - 1) * 2);
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(b.as_ptr().add(1) as *const u16, n)))
    }
}

/// Without the user's number, and short: the last parts say little, the first ones which part of Windows it is.
fn short(name: &str) -> String {
    let parts: Vec<&str> = name.trim_start_matches(r"\REGISTRY\").split('\\')
        .map(|p| if p.starts_with("S-1-5-21-") { if p.ends_with("_Classes") { "user_Classes" } else { "user" } } else { p }).collect();
    if parts.len() > 8 { format!(r"{}\…", parts[..8].join(r"\")) } else { parts.join(r"\") }
}

/// "3x name, 2x name …", the most frequent first.
fn summary(names: impl Iterator<Item = String>) -> String {
    let mut n: HashMap<String, u32> = HashMap::new();
    for x in names { *n.entry(x).or_default() += 1; }
    let mut v: Vec<(String, u32)> = n.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let more = v.len().saturating_sub(8);
    let mut s = v.iter().take(8).map(|(n, c)| format!("{c}x {n}")).collect::<Vec<_>>().join(", ");
    if more > 0 { s += &format!(", and {more} others"); }
    s
}

#[derive(Default)]
pub struct Watch { kind: Option<u32>, buf: Vec<u64>, known: HashSet<usize>, last: HashSet<usize>, lines: u32, looks: u32 }

impl Watch {
    /// Look once. Keys count as new when two looks in a row see them, so that short work doesn't.
    pub fn look(&mut self) {
        if self.lines >= LINES { return; }
        self.looks += 1;
        if self.kind.is_none() {
            if self.looks > 3 { return; }
            self.kind = key_kind(&mut self.buf);
        }
        let Some(kind) = self.kind else { return };
        let now: HashSet<usize> = handles(&mut self.buf).into_iter().filter(|h| h.1 == kind).map(|h| h.0).collect();
        if now.is_empty() { return; }
        self.known.retain(|h| now.contains(h));
        let new: Vec<usize> = now.iter().filter(|h| self.last.contains(h) && !self.known.contains(h)).copied().collect();
        // (the first two minutes: everything is still being loaded)
        if self.looks < 60 { self.known.extend(&new); }
        else if new.len() >= MANY {
            self.known.extend(&new);
            self.lines += 1;
            crate::modules::log(&format!("keys open: {} now, {} new: {}", now.len(), new.len(), summary(new.iter().filter_map(|h| name(*h)).map(|n| short(&n)))));
        }
        self.last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(short(r"\REGISTRY\MACHINE\SOFTWARE\Classes"), r"MACHINE\SOFTWARE\Classes");
        assert_eq!(short(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001_Classes\CLSID"), r"USER\user_Classes\CLSID");
        assert_eq!(short(r"\REGISTRY\USER\S-1-5-21-1-2-3-1001\a\b\c\d\e\f\g"), r"USER\user\a\b\c\d\e\f\…");
        assert_eq!(summary(["b", "a", "b"].into_iter().map(String::from)), "2x b, 1x a");
    }

    /// Against the real system: a key is found by its type and named.
    #[test]
    fn finds_an_open_key() {
        use windows::Win32::System::Registry::*;
        let mut buf = Vec::new();
        let Some(kind) = key_kind(&mut buf) else { return }; // (Wine doesn't tell a process its handles)
        let mut k = HKEY::default();
        unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, windows::core::w!(r"SOFTWARE\Microsoft"), None, KEY_READ, &mut k) }.ok().unwrap();
        assert!(handles(&mut buf).contains(&(k.0 as usize, kind)));
        assert!(name(k.0 as usize).is_some_and(|n| n.to_lowercase().ends_with(r"\software\microsoft")));
        unsafe { let _ = RegCloseKey(k); }
    }
}
