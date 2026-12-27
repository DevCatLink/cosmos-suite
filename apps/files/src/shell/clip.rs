//! Clipboard in Windows' own file format, so Copy/Cut/Paste work both ways with File Explorer,
//! mail and chat apps: CF_HDROP (the file list) + "Preferred DropEffect" (copy or move), plus the
//! paths as text. Plain Win32 clipboard calls: the data stays on the clipboard after we exit.

use std::path::PathBuf;

use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

const CF_HDROP: u32 = 15;
const CF_UNICODETEXT: u32 = 13;
pub const DROPEFFECT_COPY: u32 = 1;
pub const DROPEFFECT_MOVE: u32 = 2;

fn preferred_effect_format() -> u32 { unsafe { RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) } }

fn wide_list(paths: &[PathBuf]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths { v.extend(p.as_os_str().to_string_lossy().encode_utf16()); v.push(0); }
    v.push(0);
    v
}

/// DROPFILES header + double-NUL-terminated wide list.
pub fn hdrop_bytes(paths: &[PathBuf]) -> Vec<u8> {
    let mut b: Vec<u8> = Vec::new();
    b.extend(20u32.to_le_bytes()); // pFiles
    b.extend([0u8; 8]); // pt
    b.extend(0u32.to_le_bytes()); // fNC
    b.extend(1u32.to_le_bytes()); // fWide
    for c in wide_list(paths) { b.extend(c.to_le_bytes()); }
    b
}

fn global(bytes: &[u8]) -> Option<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let p = GlobalLock(h);
        if p.is_null() { return None; }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        Some(h)
    }
}

/// Put files on the clipboard; `cut` = Explorer's Cut (the paste moves them).
pub fn set_files(hwnd: HWND, paths: &[PathBuf], cut: bool) -> bool {
    let text: Vec<u8> = paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\r\n")
        .encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect();
    let effect = (if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY | 4 }).to_le_bytes(); // 4 = LINK, as Explorer does for copy
    let items = [(CF_HDROP, hdrop_bytes(paths)), (preferred_effect_format(), effect.to_vec()), (CF_UNICODETEXT, text)];
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return false; }
        let _ = EmptyClipboard();
        let mut ok = true;
        for (fmt, bytes) in &items {
            match global(bytes) {
                Some(h) => if SetClipboardData(*fmt, Some(HANDLE(h.0))).is_err() { ok = false; },
                None => ok = false,
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

pub fn set_text(hwnd: HWND, s: &str) -> bool {
    let b: Vec<u8> = s.encode_utf16().chain(std::iter::once(0)).flat_map(|c| c.to_le_bytes()).collect();
    unsafe {
        if OpenClipboard(Some(hwnd)).is_err() { return false; }
        let _ = EmptyClipboard();
        let ok = global(&b).is_some_and(|h| SetClipboardData(CF_UNICODETEXT, Some(HANDLE(h.0))).is_ok());
        let _ = CloseClipboard();
        ok
    }
}

/// Text on the clipboard (the first few thousand characters).
pub fn get_text(hwnd: HWND) -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() || OpenClipboard(Some(hwnd)).is_err() { return None; }
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let h = HGLOBAL(h.0);
            let p = GlobalLock(h) as *const u16;
            if !p.is_null() {
                let t = std::slice::from_raw_parts(p, (GlobalSize(h) / 2).min(8192));
                out = Some(String::from_utf16_lossy(&t[..t.iter().position(|c| *c == 0).unwrap_or(t.len())]));
                let _ = GlobalUnlock(h);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Paths from an HDROP handle.
pub fn hdrop_paths(h: HDROP) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(h, 0xFFFF_FFFF, None);
        (0..n).filter_map(|i| {
            let len = DragQueryFileW(h, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let got = DragQueryFileW(h, i, Some(&mut buf)) as usize;
            (got > 0).then(|| PathBuf::from(String::from_utf16_lossy(&buf[..got])))
        }).collect()
    }
}

/// Files on the clipboard and whether they were cut (move) rather than copied.
pub fn get_files(hwnd: HWND) -> Option<(Vec<PathBuf>, bool)> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP).is_err() { return None; }
        if OpenClipboard(Some(hwnd)).is_err() { return None; }
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_HDROP) {
            let paths = hdrop_paths(HDROP(h.0));
            let mut cut = false;
            if let Ok(e) = GetClipboardData(preferred_effect_format()) {
                let p = GlobalLock(HGLOBAL(e.0));
                if !p.is_null() { cut = *(p as *const u32) & DROPEFFECT_MOVE != 0 && *(p as *const u32) & DROPEFFECT_COPY == 0; let _ = GlobalUnlock(HGLOBAL(e.0)); }
            }
            if !paths.is_empty() { out = Some((paths, cut)); }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Anything pasteable? (cheap: no clipboard open)
pub fn has_files() -> bool { unsafe { IsClipboardFormatAvailable(CF_HDROP).is_ok() } }

/// Changes with every change of the clipboard.
pub fn number() -> u32 { unsafe { GetClipboardSequenceNumber() } }

/// After pasting a Cut, empty the clipboard like Explorer (the files are gone from the source).
pub fn clear(hwnd: HWND) {
    unsafe { if OpenClipboard(Some(hwnd)).is_ok() { let _ = EmptyClipboard(); let _ = CloseClipboard(); } }
}
