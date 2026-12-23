//! `GalaxySettings.exe --page …` while a Settings window is already open: that window shows the
//! page and comes to the front, instead of a second window. (Without `--page` a new window opens.)
//! The arguments travel as WM_COPYDATA; all they can do is choose a page (pure/search.rs `target`).

use std::sync::Mutex;

use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Marks our own WM_COPYDATA ("GSpg").
const MAGIC: usize = 0x4753_7067;
const MAX: usize = 4096;

static ARGS: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// True: an open window took the arguments over, so this process is done.
pub fn hand_over(args: &[String]) -> bool {
    if !args.iter().any(|a| a == "--page") || args.iter().any(|a| a == "--perf") { return false; }
    let data = args.join("\0");
    if data.len() > MAX { return false; }
    let cds = COPYDATASTRUCT { dwData: MAGIC, cbData: data.len() as u32, lpData: data.as_ptr() as *mut _ };
    let mut after = None;
    unsafe {
        while let Ok(h) = FindWindowExW(None, after, windows::core::w!("GalaxyStudio.Settings"), None) {
            after = Some(h);
            // a closing window is hidden while its last changes finish
            if !IsWindowVisible(h).as_bool() { continue; }
            // older versions don't know the message and answer 0
            let mut took = 0usize;
            let sent = SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut took));
            if sent.0 == 0 || took != 1 { continue; }
            if IsIconic(h).as_bool() { let _ = ShowWindowAsync(h, SW_RESTORE); }
            let _ = SetForegroundWindow(h);
            return true;
        }
    }
    false
}

/// WM_COPYDATA arrived in our window. True when it was ours.
pub fn received(l: LPARAM) -> bool {
    if l.0 == 0 { return false; }
    let c = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    if c.dwData != MAGIC || c.lpData.is_null() || c.cbData as usize > MAX { return false; }
    let b = unsafe { std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize) };
    let Ok(s) = std::str::from_utf8(b) else { return false };
    *ARGS.lock().unwrap() = Some(s.split('\0').map(str::to_string).collect());
    true
}

pub fn take() -> Option<Vec<String>> { ARGS.lock().unwrap().take() }
