//! What GalaxyChat.exe and the writing helper (GalaxyAI.exe) share: the helper's settings, how it is found,
//! started and asked for its state. The helper is a program of its own, so that its hotkey works while the main
//! window is closed and so that it doesn't keep GalaxyChat.exe in use when an update wants to replace it.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::util::{data_dir, wide};

pub const CLASS: PCWSTR = w!("GalaxyStudio.AI");
/// Show the window (a second start does this).
pub const WM_SHOW: u32 = WM_APP + 20;
/// Settings changed: read them again.
pub const WM_RELOAD: u32 = WM_APP + 21;
/// Answers with the `STATUS_…` bits and the helper's version.
pub const WM_STATUS: u32 = WM_APP + 22;
/// Delete the downloaded model.
pub const WM_FORGET_MODEL: u32 = WM_APP + 23;
/// Sent both ways between the helper and the main window: the other one is loading the model, so give the memory
/// back if there is nothing to do right now.
pub const WM_FREE: u32 = WM_APP + 24;
/// To the helper: chats, projects or notes have changed here, or there is a wish for `local::sync`.
pub const WM_SYNC: u32 = WM_APP + 25;
/// To the main window: something came from another PC, or the state of the connection changed.
pub const WM_SYNCED: u32 = WM_APP + 26;

/// From Cosmos Trade: the race was switched on or off there.
#[allow(dead_code)]
pub const WM_RACE: u32 = WM_APP + 27;

#[allow(dead_code)] // only the helper sets it
pub const STATUS_RUNNING: usize = 1;
pub const STATUS_HOTKEY: usize = 2;
pub const STATUS_MODEL: usize = 4;
pub const STATUS_LOADING: usize = 8;
/// The model is the smaller one of versions 0.3.0 to 0.3.2.
pub const STATUS_SMALL: usize = 16;
/// The helper waits for the Copilot key.
pub const STATUS_COPILOT: usize = 32;
/// The Copilot key has been pressed since the helper started.
pub const STATUS_COPILOT_SEEN: usize = 64;

/// This version as a number (0.3.0 → 0x000300), in the status above bit 8.
pub fn version_number() -> usize {
    env!("CARGO_PKG_VERSION").split('.').fold(0, |n, p| n << 8 | p.parse::<usize>().unwrap_or(0))
}

/// The hotkeys offered in Settings. Free on German keyboards too, where Ctrl+Alt is AltGr (@, €, µ …).
pub const HOTKEYS: [(&str, HOT_KEY_MODIFIERS, VIRTUAL_KEY); 3] = [
    ("Ctrl+Alt+G", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_ALT.0), VK_G),
    ("Ctrl+Shift+Space", HOT_KEY_MODIFIERS(MOD_CONTROL.0 | MOD_SHIFT.0), VK_SPACE),
    ("Alt+Shift+G", HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_SHIFT.0), VK_G),
];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    /// The helper listens for the Copilot key.
    pub copilot_key: bool,
    /// It opens the small window that asks the local AI. Off: the writing helper.
    pub copilot_asks: bool,
    pub hotkey: String,
    /// Use the NPU where there is one and Qualcomm's files for it are in place.
    pub npu: bool,
    /// The helper itself switched the NPU off, because the PC restarted while it was working.
    pub npu_restarted: bool,
}
impl Default for Config {
    fn default() -> Self { Config { enabled: true, copilot_key: true, copilot_asks: true, hotkey: HOTKEYS[0].0.into(), npu: true, npu_restarted: false } }
}
impl Config {
    /// Position in HOTKEYS (an unknown name counts as the first).
    pub fn hotkey_index(&self) -> usize { HOTKEYS.iter().position(|h| h.0 == self.hotkey).unwrap_or(0) }
}

fn path() -> PathBuf { data_dir().join("helper.json") }

/// None: never saved, so this is the first start with the helper.
pub fn load() -> Option<Config> { serde_json::from_slice(&std::fs::read(path()).ok()?).ok() }

pub fn save(c: &Config) {
    let _ = std::fs::create_dir_all(data_dir());
    let tmp = path().with_extension("json.tmp");
    if std::fs::write(&tmp, serde_json::to_string_pretty(c).unwrap_or_default()).is_ok() { let _ = std::fs::rename(&tmp, path()); }
}

/// The main window, and how a second start hands its arguments over to it.
pub const MAIN: PCWSTR = w!("GalaxyStudio.Chat");
pub const COPYDATA_ARGS: usize = 0x4743_4854; // "GCHT"

/// Hands a text to the main window and lets it come to the front. False: it is not running or hangs.
pub fn hand_over(kind: usize, text: &str) -> bool {
    unsafe {
        let Ok(h) = FindWindowW(MAIN, None) else { return false };
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let payload: Vec<u16> = text.encode_utf16().collect();
        let cds = COPYDATASTRUCT { dwData: kind, cbData: (payload.len() * 2) as u32, lpData: payload.as_ptr() as _ };
        // with a time limit: if the running window hangs, this process must not hang with it
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize), SMTO_ABORTIFHUNG, 5000, None).0 != 0
    }
}

fn exe() -> Option<PathBuf> { Some(std::env::current_exe().ok()?.with_file_name("GalaxyAI.exe")).filter(|p| p.is_file()) }

pub fn installed() -> bool { exe().is_some() }

pub fn window() -> Option<HWND> { unsafe { FindWindowW(CLASS, None).ok() } }

pub fn tell(msg: u32) -> bool { window().is_some_and(|h| unsafe { PostMessageW(Some(h), msg, WPARAM(0), LPARAM(0)) }.is_ok()) }

/// 0 when the helper isn't running (or hangs).
pub fn status() -> usize {
    let mut r = 0usize;
    if let Some(h) = window() { unsafe { SendMessageTimeoutW(h, WM_STATUS, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 300, Some(&mut r)); } }
    r
}

pub fn start(arg: &str) -> bool { exe().is_some_and(|e| std::process::Command::new(e).arg(arg).spawn().is_ok()) }

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Galaxy AI");

/// The helper starts with Windows while it is switched on (per user, HKCU only).
fn set_run_entry(on: bool) {
    unsafe {
        match exe().filter(|_| on) {
            Some(e) => {
                let cmd = wide(&format!("\"{}\" --background", e.display()));
                let _ = RegSetKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE, REG_SZ.0, Some(cmd.as_ptr() as _), (cmd.len() * 2) as u32);
            }
            None => { let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE); }
        }
    }
}

/// Makes the helper match `c`: running with the current settings, or gone.
pub fn apply(c: &Config) {
    save(c);
    set_run_entry(c.enabled);
    if !c.enabled { tell(WM_CLOSE); } else if !tell(WM_RELOAD) { start("--background"); }
}

/// When the main window starts: switches the helper on the first time, and replaces one that an update left
/// running in its old version.
pub fn check_at_start() {
    if !installed() { return; }
    let Some(c) = load() else { apply(&Config::default()); return };
    if !c.enabled { return; }
    let st = status();
    if st == 0 { if window().is_none() { start("--background"); } return; }
    if st >> 8 != version_number() && tell(WM_CLOSE) {
        std::thread::spawn(|| {
            for _ in 0..50 { std::thread::sleep(std::time::Duration::from_millis(100)); if window().is_none() { break; } }
            start("--background");
        });
    }
}
